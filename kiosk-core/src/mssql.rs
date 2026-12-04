use std::time::{Duration, Instant};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use bb8::{ManageConnection, Pool};
use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime, TimeZone};
use chrono_tz::America;
use rand::RngCore;
use sha2::{Digest, Sha256};
use tiberius::{Client as TdsClient, Config, Row};
use tokio::net::TcpStream;
use tokio::sync::RwLock;
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};
use uuid::Uuid;

use crate::domain::{
    BookingConfirmation, BookingView, Client, ClientDetails, ClientRecord, ClientSummary, DayAvailability,
    DayStatus, Note, PaymentStatus, Service, ServiceOption, Slot, SlotStatus,
};
use crate::error::{Result, StoreError};
use crate::store::NOTE_LIMIT;

const MENU_CACHE_TTL: Duration = Duration::from_secs(60);

struct TiberiusManager {
    config: Config,
}

impl ManageConnection for TiberiusManager {
    type Connection = TdsClient<Compat<TcpStream>>;
    type Error = tiberius::error::Error;

    async fn connect(&self) -> std::result::Result<Self::Connection, Self::Error> {
        let tcp = TcpStream::connect(self.config.get_addr()).await?;
        tcp.set_nodelay(true)?;
        TdsClient::connect(self.config.clone(), tcp.compat_write()).await
    }

    async fn is_valid(&self, conn: &mut Self::Connection) -> std::result::Result<(), Self::Error> {
        conn.simple_query("SELECT 1").await?.into_results().await?;
        Ok(())
    }

    fn has_broken(&self, _conn: &mut Self::Connection) -> bool {
        false
    }
}

/// Async SQL Server 2025 store for the Healing Hideaway kiosk.
///
/// All timestamps are converted to/from Central time (`America/Chicago`) at this
/// boundary so SQL Server `DATETIMEOFFSET(0)` columns always receive `-06:00` / `-05:00`.
pub struct MssqlStore {
    pool: Pool<TiberiusManager>,
    menu_cache: RwLock<Option<(Instant, Vec<Service>)>>,
    website_url: String,
    allow_unpriced: bool,
}

pub struct MssqlConfig {
    pub database_url: String,
    pub website_url: String,
    pub allow_unpriced: bool,
}

impl MssqlStore {
    pub async fn connect(cfg: MssqlConfig) -> Result<Self> {
        let config = Config::from_ado_string(&cfg.database_url).map_err(|_| StoreError::DatabaseUnavailable)?;
        let manager = TiberiusManager { config };
        let pool = Pool::builder()
            .max_size(8)
            .connection_timeout(Duration::from_secs(5))
            .build(manager)
            .await
            .map_err(|_| StoreError::DatabaseUnavailable)?;

        // Verify connectivity eagerly? No — if SQL Server is temporarily down at
        // boot, the pool will retry on each request and surface DatabaseUnavailable.
        Ok(Self {
            pool,
            menu_cache: RwLock::new(None),
            website_url: cfg.website_url,
            allow_unpriced: cfg.allow_unpriced,
        })
    }

    /// Exposes a connection for integration tests or health checks.
    pub async fn ping(&self) -> Result<()> {
        let mut conn = self.conn().await?;
        conn.simple_query("SELECT 1")
            .await
            .map_err(|_| StoreError::DatabaseUnavailable)?
            .into_results()
            .await
            .map_err(|_| StoreError::DatabaseUnavailable)?;
        Ok(())
    }

    async fn conn(&self) -> Result<bb8::PooledConnection<'_, TiberiusManager>> {
        self.pool.get().await.map_err(|_| StoreError::DatabaseUnavailable)
    }

    pub async fn list_services(&self) -> Result<Vec<Service>> {
        {
            let guard = self.menu_cache.read().await;
            if let Some((fetched_at, services)) = guard.as_ref()
                && fetched_at.elapsed() < MENU_CACHE_TTL
            {
                return Ok(services.clone());
            }
        }

        let mut conn = self.conn().await?;
        let rows = conn
            .query(
                "SELECT service_id, name, description, sort_order, minutes, price_cents \
                 FROM hh.v_service_menu ORDER BY sort_order, minutes",
                &[],
            )
            .await
            .map_err(map_tiberius_err)?
            .into_first_result()
            .await
            .map_err(map_tiberius_err)?;

        let mut services: Vec<Service> = Vec::new();
        for row in rows {
            let service_id = row.get::<i32, _>("service_id").unwrap_or_default() as u32;
            let name = row.get::<&str, _>("name").unwrap_or_default().to_string();
            let description = row.get::<&str, _>("description").unwrap_or_default().to_string();
            let minutes = row.get::<i16, _>("minutes").unwrap_or_default() as u32;
            let price_cents = row.get::<i64, _>("price_cents");

            let option = ServiceOption { minutes, price_cents };
            if let Some(existing) = services.iter_mut().find(|s| s.id == service_id) {
                existing.options.push(option);
            } else {
                services.push(Service { id: service_id, name, description, options: vec![option] });
            }
        }

        *self.menu_cache.write().await = Some((Instant::now(), services.clone()));
        Ok(services)
    }

    pub async fn month_days(
        &self,
        year: i32,
        month: u32,
        minutes: u32,
        now: NaiveDateTime,
    ) -> Result<Vec<DayAvailability>> {
        let mut conn = self.conn().await?;
        let year_i16 = i16::try_from(year).map_err(|_| StoreError::InvalidTime)?;
        let month_u8 = u8::try_from(month).map_err(|_| StoreError::InvalidTime)?;
        let minutes_i16 = i16::try_from(minutes).map_err(|_| StoreError::UnknownService)?;
        let now_tz = to_central_offset(now);

        let rows = conn
            .query(
                "SELECT day_date, day_status, open_count FROM hh.fn_month_days(@P1, @P2, @P3, @P4) ORDER BY day_date",
                &[&year_i16, &month_u8, &minutes_i16, &now_tz],
            )
            .await
            .map_err(map_tiberius_err)?
            .into_first_result()
            .await
            .map_err(map_tiberius_err)?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let Some(date) = row.get::<NaiveDate, _>("day_date") else { continue };
            let status_str = row.get::<&str, _>("day_status").unwrap_or("Closed");
            let status = match status_str {
                "Past" => DayStatus::Past,
                "Closed" => DayStatus::Closed,
                "Open" => DayStatus::Open,
                "Limited" => DayStatus::Limited,
                "Full" => DayStatus::Full,
                _ => DayStatus::Closed,
            };
            out.push(DayAvailability { date, status });
        }
        Ok(out)
    }

    pub async fn day_slots(&self, date: NaiveDate, minutes: u32, now: NaiveDateTime) -> Result<Vec<Slot>> {
        let mut conn = self.conn().await?;
        let minutes_i16 = i16::try_from(minutes).map_err(|_| StoreError::UnknownService)?;
        let now_tz = to_central_offset(now);

        let rows = conn
            .query(
                "SELECT start_time, starts_at, ends_at, is_open FROM hh.fn_day_slots(@P1, @P2, @P3) ORDER BY start_time",
                &[&date, &minutes_i16, &now_tz],
            )
            .await
            .map_err(map_tiberius_err)?
            .into_first_result()
            .await
            .map_err(map_tiberius_err)?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let Some(start_time) = row.get::<NaiveTime, _>("start_time") else { continue };
            let is_open = row.get::<bool, _>("is_open").unwrap_or(false);
            out.push(Slot {
                start: start_time.format("%H:%M").to_string(),
                label: start_time.format("%-I:%M %p").to_string(),
                status: if is_open { SlotStatus::Open } else { SlotStatus::Unavailable },
            });
        }
        Ok(out)
    }

    pub async fn create_booking(
        &self,
        service_id: u32,
        minutes: u32,
        date: NaiveDate,
        start: &str,
        client: ClientDetails,
        now: NaiveDateTime,
    ) -> Result<BookingConfirmation> {
        let time = NaiveTime::parse_from_str(start, "%H:%M").map_err(|_| StoreError::InvalidTime)?;
        let phone_digits: String = client.phone.chars().filter(char::is_ascii_digit).collect();
        let client_name = client.name.trim();
        let email = client.email.trim();
        if phone_digits.len() < 7 || email.is_empty() || !email.contains('@') {
            return Err(StoreError::ContactRequired);
        }

        let starts_at = to_central_offset(date.and_time(time));
        let now_tz = to_central_offset(now);
        let service_id_i32 = i32::try_from(service_id).map_err(|_| StoreError::UnknownService)?;
        let minutes_i16 = i16::try_from(minutes).map_err(|_| StoreError::UnknownService)?;

        let mut raw_token = [0u8; 32];
        rand::rng().fill_bytes(&mut raw_token);
        let token = URL_SAFE_NO_PAD.encode(raw_token);
        let token_hash = Sha256::digest(token.as_bytes());
        let token_hash_slice: &[u8] = &token_hash;

        let mut conn = self.conn().await?;
        let res = conn
            .query(
                "DECLARE @booking_id UNIQUEIDENTIFIER; \
                 EXEC hh.usp_create_booking \
                     @client_name = @P1, \
                     @phone_digits = @P2, \
                     @email = @P3, \
                     @service_id = @P4, \
                     @minutes = @P5, \
                     @starts_at = @P6, \
                     @source = @P7, \
                     @token_hash = @P8, \
                     @allow_unpriced = @P9, \
                     @now = @P10, \
                     @booking_id = @booking_id OUTPUT; \
                 SELECT @booking_id AS booking_id;",
                &[
                    &client_name,
                    &phone_digits.as_str(),
                    &email,
                    &service_id_i32,
                    &minutes_i16,
                    &starts_at,
                    &"Kiosk",
                    &token_hash_slice,
                    &self.allow_unpriced,
                    &now_tz,
                ],
            )
            .await;

        let rows = match res {
            Ok(stream) => stream.into_first_result().await.map_err(|e| self.map_booking_err(e)),
            Err(e) => Err(self.map_booking_err(e)),
        };

        let rows = match rows {
            Ok(r) => r,
            Err(StoreError::UnknownService) => {
                *self.menu_cache.write().await = None;
                return Err(StoreError::UnknownService);
            }
            Err(e) => return Err(e),
        };

        let booking_id = rows
            .first()
            .and_then(|r| r.get::<Uuid, _>("booking_id"))
            .ok_or(StoreError::DatabaseError)?;

        // Fetch service name & price from menu (cached).
        let services = self.list_services().await?;
        let (service_name, price_cents) = services
            .iter()
            .find(|s| s.id == service_id)
            .and_then(|s| s.options.iter().find(|o| o.minutes == minutes).map(|o| (s.name.clone(), o.price_cents)))
            .unwrap_or_else(|| ("Massage".into(), None));

        let appointment_url = Some(format!("{}/appointment/{token}", self.website_url.trim_end_matches('/')));

        Ok(BookingConfirmation {
            id: booking_id,
            service_name,
            minutes,
            date,
            start_label: time.format("%-I:%M %p").to_string(),
            price_cents,
            appointment_url,
        })
    }

    // ---- Staff area ----

    pub async fn list_clients(&self, query: &str, now: NaiveDateTime) -> Result<Vec<ClientSummary>> {
        let mut conn = self.conn().await?;
        let q = query.trim();
        let q_like = format!("%{q}%");
        let q_digits: String = q.chars().filter(char::is_ascii_digit).collect();
        let q_digits_like = format!("%{q_digits}%");
        let now_tz = to_central_offset(now);

        let rows = conn
            .query(
                "SELECT client_id, name, phone_digits, email, booking_count, unpaid_count, note_count, next_visit_at \
                 FROM hh.v_client_summary \
                 WHERE @P1 = '' \
                    OR name LIKE @P2 \
                    OR email LIKE @P2 \
                    OR (@P3 <> '' AND phone_digits LIKE @P4) \
                 ORDER BY name",
                &[&q, &q_like.as_str(), &q_digits.as_str(), &q_digits_like.as_str(), &now_tz],
            )
            .await
            .map_err(map_tiberius_err)?
            .into_first_result()
            .await
            .map_err(map_tiberius_err)?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let Some(id) = row.get::<Uuid, _>("client_id") else { continue };
            out.push(ClientSummary {
                id,
                name: row.get::<&str, _>("name").unwrap_or_default().to_string(),
                phone: row.get::<&str, _>("phone_digits").unwrap_or_default().to_string(),
                email: row.get::<&str, _>("email").unwrap_or_default().to_string(),
                bookings: row.get::<i32, _>("booking_count").unwrap_or(0).max(0) as usize,
                unpaid: row.get::<i32, _>("unpaid_count").unwrap_or(0).max(0) as usize,
                notes: row.get::<i32, _>("note_count").unwrap_or(0).max(0) as usize,
                next_visit: row.get::<DateTime<FixedOffset>, _>("next_visit_at").map(from_central_offset),
            });
        }
        Ok(out)
    }

    pub async fn client_record(&self, client_id: Uuid) -> Result<ClientRecord> {
        let mut conn = self.conn().await?;
        let client_row = conn
            .query(
                "SELECT client_id, name, phone_digits, email FROM hh.client WHERE client_id = @P1",
                &[&client_id],
            )
            .await
            .map_err(map_tiberius_err)?
            .into_first_result()
            .await
            .map_err(map_tiberius_err)?
            .into_iter()
            .next()
            .ok_or(StoreError::UnknownClient)?;

        let client = Client {
            id: client_id,
            name: client_row.get::<&str, _>("name").unwrap_or_default().to_string(),
            phone: client_row.get::<&str, _>("phone_digits").unwrap_or_default().to_string(),
            email: client_row.get::<&str, _>("email").unwrap_or_default().to_string(),
        };

        let booking_rows = conn
            .query(
                "SELECT booking_id, service_name, minutes, starts_at, price_cents, payment_status, paid_at \
                 FROM hh.v_booking_staff WHERE client_id = @P1 ORDER BY starts_at DESC",
                &[&client_id],
            )
            .await
            .map_err(map_tiberius_err)?
            .into_first_result()
            .await
            .map_err(map_tiberius_err)?;

        let mut bookings = Vec::with_capacity(booking_rows.len());
        for row in booking_rows {
            let Some(id) = row.get::<Uuid, _>("booking_id") else { continue };
            let Some(starts_at) = row.get::<DateTime<FixedOffset>, _>("starts_at") else { continue };
            let pay_str = row.get::<&str, _>("payment_status").unwrap_or("Unpaid");
            let payment = if pay_str.eq_ignore_ascii_case("Paid") {
                PaymentStatus::Paid
            } else {
                PaymentStatus::Unpaid
            };
            bookings.push(BookingView {
                id,
                service_name: row.get::<&str, _>("service_name").unwrap_or_default().to_string(),
                minutes: row.get::<i16, _>("minutes").unwrap_or_default() as u32,
                start: from_central_offset(starts_at),
                price_cents: row.get::<i64, _>("price_cents"),
                payment,
                paid_at: row.get::<DateTime<FixedOffset>, _>("paid_at").map(from_central_offset),
            });
        }

        let note_rows = conn
            .query(
                "SELECT note_id, client_id, note_text, created_at, updated_at \
                 FROM hh.client_note WHERE client_id = @P1 ORDER BY created_at DESC",
                &[&client_id],
            )
            .await
            .map_err(map_tiberius_err)?
            .into_first_result()
            .await
            .map_err(map_tiberius_err)?;

        let mut notes = Vec::with_capacity(note_rows.len());
        for row in note_rows {
            notes.push(row_to_note(&row)?);
        }

        Ok(ClientRecord { client, bookings, notes })
    }

    pub async fn add_note(&self, client_id: Uuid, text: &str, now: NaiveDateTime) -> Result<Note> {
        let text = clean_note(text)?;
        let note_id = Uuid::new_v4();
        let now_tz = to_central_offset(now);
        let mut conn = self.conn().await?;

        let row = conn
            .query(
                "INSERT INTO hh.client_note (note_id, client_id, note_text, created_at) \
                 OUTPUT INSERTED.note_id, INSERTED.client_id, INSERTED.note_text, INSERTED.created_at, INSERTED.updated_at \
                 VALUES (@P1, @P2, @P3, @P4)",
                &[&note_id, &client_id, &text.as_str(), &now_tz],
            )
            .await
            .map_err(map_tiberius_err)?
            .into_first_result()
            .await
            .map_err(map_tiberius_err)?
            .into_iter()
            .next()
            .ok_or(StoreError::UnknownClient)?;

        row_to_note(&row)
    }

    pub async fn edit_note(&self, note_id: Uuid, text: &str, now: NaiveDateTime) -> Result<Note> {
        let text = clean_note(text)?;
        let now_tz = to_central_offset(now);
        let mut conn = self.conn().await?;

        let row = conn
            .query(
                "UPDATE hh.client_note SET note_text = @P2, updated_at = @P3 \
                 OUTPUT INSERTED.note_id, INSERTED.client_id, INSERTED.note_text, INSERTED.created_at, INSERTED.updated_at \
                 WHERE note_id = @P1",
                &[&note_id, &text.as_str(), &now_tz],
            )
            .await
            .map_err(map_tiberius_err)?
            .into_first_result()
            .await
            .map_err(map_tiberius_err)?
            .into_iter()
            .next()
            .ok_or(StoreError::UnknownNote)?;

        row_to_note(&row)
    }

    pub async fn delete_note(&self, note_id: Uuid) -> Result<()> {
        let mut conn = self.conn().await?;
        let res = conn
            .execute("DELETE FROM hh.client_note WHERE note_id = @P1", &[&note_id])
            .await
            .map_err(map_tiberius_err)?;
        if res.total() == 0 {
            return Err(StoreError::UnknownNote);
        }
        Ok(())
    }

    pub async fn booking_price_cents(&self, booking_id: Uuid) -> Result<Option<i64>> {
        let mut conn = self.conn().await?;
        let row = conn
            .query("SELECT price_cents FROM hh.v_booking_staff WHERE booking_id = @P1", &[&booking_id])
            .await
            .map_err(map_tiberius_err)?
            .into_first_result()
            .await
            .map_err(map_tiberius_err)?
            .into_iter()
            .next()
            .ok_or(StoreError::UnknownBooking)?;
        Ok(row.get::<i64, _>("price_cents"))
    }

    pub async fn mark_paid(&self, booking_id: Uuid, paid_cents: i64, tip_cents: i64) -> Result<()> {
        let mut conn = self.conn().await?;
        let recorded_by: Option<Uuid> = None;
        let res = conn
            .execute(
                "EXEC hh.usp_record_payment @booking_id = @P1, @paid_cents = @P2, @tip_cents = @P3, @recorded_by = @P4",
                &[&booking_id, &paid_cents, &tip_cents, &recorded_by],
            )
            .await;

        match res {
            Ok(_) => Ok(()),
            Err(tiberius::error::Error::Server(s)) => match s.code() {
                50010 => Err(StoreError::UnknownBooking),
                50011 => Err(StoreError::InvalidPayment),
                _ => Err(StoreError::DatabaseError),
            },
            Err(e) => Err(map_tiberius_err(e)),
        }
    }

    fn map_booking_err(&self, err: tiberius::error::Error) -> StoreError {
        match err {
            tiberius::error::Error::Server(s) => match s.code() {
                50001 | 50004 | 50007 => StoreError::SlotTaken,
                50002 => StoreError::UnknownService,
                50003 => StoreError::PriceNotSet,
                50005 => StoreError::ContactRequired,
                50006 => StoreError::DatabaseError,
                _ => StoreError::DatabaseError,
            },
            other => map_tiberius_err(other),
        }
    }
}

fn row_to_note(row: &Row) -> Result<Note> {
    let id = row.get::<Uuid, _>("note_id").ok_or(StoreError::DatabaseError)?;
    let client_id = row.get::<Uuid, _>("client_id").ok_or(StoreError::DatabaseError)?;
    let text = row.get::<&str, _>("note_text").unwrap_or_default().to_string();
    let created_at = row
        .get::<DateTime<FixedOffset>, _>("created_at")
        .map(from_central_offset)
        .ok_or(StoreError::DatabaseError)?;
    let edited_at = row.get::<DateTime<FixedOffset>, _>("updated_at").map(from_central_offset);
    Ok(Note { id, client_id, text, created_at, edited_at })
}

fn clean_note(text: &str) -> Result<String> {
    let text = text.trim();
    if text.is_empty() {
        return Err(StoreError::EmptyNote);
    }
    if text.chars().count() > NOTE_LIMIT {
        return Err(StoreError::NoteTooLong { limit: NOTE_LIMIT });
    }
    Ok(text.to_string())
}

fn to_central_offset(naive: NaiveDateTime) -> DateTime<FixedOffset> {
    America::Chicago
        .from_local_datetime(&naive)
        .earliest()
        .or_else(|| America::Chicago.from_local_datetime(&naive).latest())
        .expect("valid Central time")
        .fixed_offset()
}

fn from_central_offset(dt: DateTime<FixedOffset>) -> NaiveDateTime {
    dt.with_timezone(&America::Chicago).naive_local()
}

fn map_tiberius_err(err: tiberius::error::Error) -> StoreError {
    match err {
        tiberius::error::Error::Io { .. } => StoreError::DatabaseUnavailable,
        tiberius::error::Error::Server(_) => StoreError::DatabaseError,
        _ => StoreError::DatabaseUnavailable,
    }
}
