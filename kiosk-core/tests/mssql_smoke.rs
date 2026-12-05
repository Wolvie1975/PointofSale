use std::collections::HashMap;
use std::time::SystemTime;

use chrono::{DateTime, Datelike, Duration, NaiveTime, Timelike, Utc, Weekday};
use chrono_tz::America;
use kiosk_core::availability::{DayHours, Schedule, slots_for_day};
use kiosk_core::mssql::{MssqlConfig, MssqlStore};

#[tokio::test]
#[ignore = "requires live SQL Server via DATABASE_URL or HH_TEST_CONNECTION"]
async fn smoke_check_connection_and_menu() {
    let env_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.env");
    if let Err(e) = dotenvy::from_path(&env_path) {
        eprintln!("dotenvy error loading {}: {e:?}", env_path.display());
    }
    let database_url = std::env::var("HH_TEST_CONNECTION")
        .or_else(|_| std::env::var("DATABASE_URL"))
        .expect("HH_TEST_CONNECTION or DATABASE_URL must be set");

    let store = MssqlStore::connect(MssqlConfig {
        database_url,
        website_url: "https://healinghideaway.local".to_string(),
        allow_unpriced: true,
    })
    .await
    .expect("connect");

    store.ping().await.expect("SELECT 1 failed");
    println!("ping: OK");

    let services = store.list_services().await.expect("list_services failed");
    println!("services count: {}", services.len());
    for s in &services {
        println!("  service {}: {} ({} options)", s.id, s.name, s.options.len());
    }

    let now = DateTime::<Utc>::from(SystemTime::now())
        .with_timezone(&America::Chicago)
        .naive_local();
    let days = store
        .month_days(now.date().year(), now.date().month(), 60, now)
        .await
        .expect("month_days failed");
    println!("month_days count: {}", days.len());

    let slots = store.day_slots(now.date(), 60, now).await.expect("day_slots failed");
    println!("today slots count: {}", slots.len());

    let clients = store.list_clients("", now).await.expect("list_clients failed");
    println!("clients count: {}", clients.len());
}

/// Phase 5.4 reference test: compares `kiosk_core::availability::slots_for_day`
/// against SQL Server's `hh.fn_day_slots` across 7 days.
#[tokio::test]
#[ignore = "requires live SQL Server via HH_TEST_CONNECTION or DATABASE_URL"]
async fn slots_for_day_matches_fn_day_slots() {
    let env_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.env");
    let _ = dotenvy::from_path(&env_path);
    let database_url = std::env::var("HH_TEST_CONNECTION")
        .or_else(|_| std::env::var("DATABASE_URL"))
        .expect("HH_TEST_CONNECTION or DATABASE_URL must be set");

    let store = MssqlStore::connect(MssqlConfig {
        database_url,
        website_url: "https://healinghideaway.local".to_string(),
        allow_unpriced: true,
    })
    .await
    .expect("connect");

    // Truncate seconds so SQL DATETIMEOFFSET(0) and Rust `now` match exactly.
    let now_raw = DateTime::<Utc>::from(SystemTime::now())
        .with_timezone(&America::Chicago)
        .naive_local();
    let now = now_raw.date().and_time(
        NaiveTime::from_hms_opt(now_raw.time().hour(), now_raw.time().minute(), now_raw.time().second()).unwrap(),
    );

    let info = store.staff_schedule().await.expect("staff_schedule");
    let mut weekly = HashMap::new();
    for h in &info.hours {
        let wd = match h.iso_weekday {
            1 => Weekday::Mon,
            2 => Weekday::Tue,
            3 => Weekday::Wed,
            4 => Weekday::Thu,
            5 => Weekday::Fri,
            6 => Weekday::Sat,
            7 => Weekday::Sun,
            _ => continue,
        };
        let open = NaiveTime::parse_from_str(&h.opens_at, "%I:%M %p").expect("opens_at");
        let close = NaiveTime::parse_from_str(&h.closes_at, "%I:%M %p").expect("closes_at");
        let lunch = match (&h.lunch_start, &h.lunch_end) {
            (Some(s), Some(e)) => Some((
                NaiveTime::parse_from_str(s, "%I:%M %p").expect("lunch_start"),
                NaiveTime::parse_from_str(e, "%I:%M %p").expect("lunch_end"),
            )),
            _ => None,
        };
        weekly.insert(wd, DayHours { open, close, lunch });
    }

    let today = now.date();
    let blocks: Vec<_> = store
        .staff_blocks(today)
        .await
        .expect("staff_blocks")
        .into_iter()
        .map(|b| (b.starts_at, b.ends_at))
        .collect();
    let schedule = Schedule {
        weekly,
        buffer: Duration::minutes(i64::from(info.buffer_minutes)),
        step: Duration::minutes(i64::from(info.step_minutes)),
        min_notice: Duration::minutes(i64::from(info.min_notice_minutes)),
        blocks,
    };

    let bookings = store
        .staff_bookings(today, today + Duration::days(7))
        .await
        .expect("staff_bookings");
    let busy: Vec<_> = bookings
        .into_iter()
        .filter(|b| b.status == "Booked")
        .map(|b| (b.start, b.end))
        .collect();

    for offset in 0..7 {
        let day = today + Duration::days(offset);
        let sql_slots = store.day_slots(day, 60, now).await.expect("day_slots");
        let rust_slots = slots_for_day(day, 60, &schedule, &busy, now);
        assert_eq!(rust_slots, sql_slots, "mismatch on {day}");
    }
}
