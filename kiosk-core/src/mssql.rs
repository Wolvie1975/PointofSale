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
    BookingConfirmation, BookingView, CheckoutVisit, Client, ClientDetails, ClientRecord, ClientSummary,
    DayAvailability, DayStatus, Note, PaymentStatus, ScheduleInfo, Service, ServiceOption, Slot, SlotStatus,
    StaffBooking, TimeBlock, ToRecordBooking, WeeklyHourRow,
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
        let config = Config::from_ado_string(&cfg.database_url).map_err(|e| {
            eprintln!("[mssql] invalid DATABASE_URL: {e}");
            StoreError::DatabaseUnavailable
        })?;
        let manager = TiberiusManager { config };
        let pool = Pool::builder()
            .max_size(8)
            .connection_timeout(Duration::from_secs(5))
            .build(manager)
            .await
            .map_err(|e| {
                eprintln!("[mssql] pool build error: {e}");
                StoreError::DatabaseUnavailable
            })?;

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

    pub async fn list_clients(&self, query: &str, _now: NaiveDateTime) -> Result<Vec<ClientSummary>> {
        let mut conn = self.conn().await?;
        let q = query.trim();
        let q_like = format!("%{q}%");
        let q_digits: String = q.chars().filter(char::is_ascii_digit).collect();
        let q_digits_like = format!("%{q_digits}%");

        let rows = conn
            .query(
                "SELECT client_id, full_name, phone_digits, email, booking_count, unpaid_count, note_count, next_visit \
                 FROM hh.v_client_summary \
                 WHERE @P1 = '' \
                    OR full_name LIKE @P2 \
                    OR email LIKE @P2 \
                    OR (@P3 <> '' AND phone_digits LIKE @P4) \
                 ORDER BY full_name",
                &[&q, &q_like.as_str(), &q_digits.as_str(), &q_digits_like.as_str()],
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
                name: row.get::<&str, _>("full_name").unwrap_or_default().to_string(),
                phone: row.get::<&str, _>("phone_digits").unwrap_or_default().to_string(),
                email: row.get::<&str, _>("email").unwrap_or_default().to_string(),
                bookings: row.get::<i32, _>("booking_count").unwrap_or(0).max(0) as usize,
                unpaid: row.get::<i32, _>("unpaid_count").unwrap_or(0).max(0) as usize,
                notes: row.get::<i32, _>("note_count").unwrap_or(0).max(0) as usize,
                next_visit: row.get::<DateTime<FixedOffset>, _>("next_visit").map(from_central_offset),
            });
        }
        Ok(out)
    }

    pub async fn client_record(&self, client_id: Uuid) -> Result<ClientRecord> {
        let mut conn = self.conn().await?;
        let client_row = conn
            .query(
                "SELECT client_id, full_name, phone_digits, email FROM hh.client WHERE client_id = @P1",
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
            name: client_row.get::<&str, _>("full_name").unwrap_or_default().to_string(),
            phone: client_row.get::<&str, _>("phone_digits").unwrap_or_default().to_string(),
            email: client_row.get::<&str, _>("email").unwrap_or_default().to_string(),
        };

        let booking_rows = conn
            .query(
                "SELECT booking_id, service_name, minutes, starts_at, price_cents, payment_state, paid_at \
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
            let pay_str = row.get::<&str, _>("payment_state").unwrap_or("Unpaid");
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
                "SELECT note_id, client_id, body, created_at, edited_at \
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
                "INSERT INTO hh.client_note (note_id, client_id, body, created_at) \
                 OUTPUT INSERTED.note_id, INSERTED.client_id, INSERTED.body, INSERTED.created_at, INSERTED.edited_at \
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
                "UPDATE hh.client_note SET body = @P2, edited_at = @P3 \
                 OUTPUT INSERTED.note_id, INSERTED.client_id, INSERTED.body, INSERTED.created_at, INSERTED.edited_at \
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

    // ---- Kiosk Check Out (CO1-Find, CO2-Visit) ----

    pub async fn find_checkout_visit(&self, contact: &str, now: NaiveDateTime) -> Result<Option<CheckoutVisit>> {
        let trimmed = contact.trim();
        let phone_digits: String = trimmed.chars().filter(char::is_ascii_digit).collect();
        let phone_key = if phone_digits.len() >= 7 { phone_digits } else { String::new() };
        let email_key = if trimmed.contains('@') { trimmed.to_lowercase() } else { String::new() };
        if phone_key.is_empty() && email_key.is_empty() {
            return Ok(None);
        }

        let today = now.date();
        let mut conn = self.conn().await?;
        let row = conn
            .query(
                "SELECT TOP 1 b.booking_id, c.full_name, b.service_name, b.minutes, b.starts_at, b.price_cents \
                 FROM hh.booking b \
                 JOIN hh.client c ON c.client_id = b.client_id \
                 WHERE b.status = 'Booked' \
                   AND CAST(b.starts_at AS DATE) = @P1 \
                   AND ((@P2 <> '' AND c.phone_digits = @P2) OR (@P3 <> '' AND LOWER(c.email) = @P3)) \
                 ORDER BY b.starts_at ASC",
                &[&today, &phone_key.as_str(), &email_key.as_str()],
            )
            .await
            .map_err(map_tiberius_err)?
            .into_first_result()
            .await
            .map_err(map_tiberius_err)?
            .into_iter()
            .next();

        let Some(row) = row else { return Ok(None) };
        let booking_id = row.get::<Uuid, _>("booking_id").ok_or(StoreError::DatabaseError)?;
        let full_name = row.get::<&str, _>("full_name").unwrap_or_default();
        let first_name = full_name.split_whitespace().next().unwrap_or("Guest").to_string();
        let service_name = row.get::<&str, _>("service_name").unwrap_or_default().to_string();
        let minutes = row.get::<i16, _>("minutes").unwrap_or_default() as u32;
        let starts_at = row
            .get::<DateTime<FixedOffset>, _>("starts_at")
            .map(from_central_offset)
            .ok_or(StoreError::DatabaseError)?;
        let price_cents = row.get::<i64, _>("price_cents");

        Ok(Some(CheckoutVisit {
            booking_id,
            first_name,
            service_name,
            minutes,
            start_label: starts_at.format("%-I:%M %p").to_string(),
            price_cents,
        }))
    }

    // ---- Staff: Today / Calendar, To Record, Blocks, Schedule ----

    pub async fn staff_bookings(&self, from_date: NaiveDate, to_date: NaiveDate) -> Result<Vec<StaffBooking>> {
        let mut conn = self.conn().await?;
        let rows = conn
            .query(
                "SELECT booking_id, client_id, full_name, service_name, minutes, starts_at, ends_at, \
                        price_cents, status, source, payment_state, paid_cents, tip_cents, total_cents, paid_at \
                 FROM hh.v_booking_staff \
                 WHERE CAST(starts_at AS DATE) BETWEEN @P1 AND @P2 \
                 ORDER BY starts_at ASC",
                &[&from_date, &to_date],
            )
            .await
            .map_err(map_tiberius_err)?
            .into_first_result()
            .await
            .map_err(map_tiberius_err)?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(row_to_staff_booking(&row)?);
        }
        Ok(out)
    }

    pub async fn staff_to_record(&self) -> Result<Vec<ToRecordBooking>> {
        let mut conn = self.conn().await?;
        let rows = conn
            .query(
                "SELECT booking_id, client_id, full_name, service_name, minutes, starts_at, price_cents \
                 FROM hh.v_to_record \
                 ORDER BY starts_at DESC",
                &[],
            )
            .await
            .map_err(map_tiberius_err)?
            .into_first_result()
            .await
            .map_err(map_tiberius_err)?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let Some(id) = row.get::<Uuid, _>("booking_id") else { continue };
            let Some(client_id) = row.get::<Uuid, _>("client_id") else { continue };
            let Some(starts_at) = row.get::<DateTime<FixedOffset>, _>("starts_at") else { continue };
            out.push(ToRecordBooking {
                id,
                client_id,
                client_name: row.get::<&str, _>("full_name").unwrap_or_default().to_string(),
                service_name: row.get::<&str, _>("service_name").unwrap_or_default().to_string(),
                minutes: row.get::<i16, _>("minutes").unwrap_or_default() as u32,
                start: from_central_offset(starts_at),
                price_cents: row.get::<i64, _>("price_cents"),
            });
        }
        Ok(out)
    }

    pub async fn staff_blocks(&self, from_date: NaiveDate) -> Result<Vec<TimeBlock>> {
        let from_tz = to_central_offset(from_date.and_hms_opt(0, 0, 0).unwrap());
        let mut conn = self.conn().await?;
        let rows = conn
            .query(
                "SELECT block_id, starts_at, ends_at, all_day, reason, note \
                 FROM hh.time_block \
                 WHERE ends_at >= @P1 \
                 ORDER BY starts_at ASC",
                &[&from_tz],
            )
            .await
            .map_err(map_tiberius_err)?
            .into_first_result()
            .await
            .map_err(map_tiberius_err)?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(row_to_time_block(&row)?);
        }
        Ok(out)
    }

    pub async fn staff_block_overlaps(
        &self,
        starts_at: NaiveDateTime,
        ends_at: NaiveDateTime,
    ) -> Result<Vec<StaffBooking>> {
        if ends_at <= starts_at {
            return Err(StoreError::InvalidBlock);
        }
        let s_tz = to_central_offset(starts_at);
        let e_tz = to_central_offset(ends_at);
        let mut conn = self.conn().await?;
        let rows = conn
            .query(
                "SELECT booking_id, client_id, full_name, service_name, minutes, starts_at, ends_at, \
                        price_cents, status, source, payment_state, paid_cents, tip_cents, total_cents, paid_at \
                 FROM hh.v_booking_staff \
                 WHERE status = 'Booked' AND starts_at < @P2 AND ends_at > @P1 \
                 ORDER BY starts_at ASC",
                &[&s_tz, &e_tz],
            )
            .await
            .map_err(map_tiberius_err)?
            .into_first_result()
            .await
            .map_err(map_tiberius_err)?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(row_to_staff_booking(&row)?);
        }
        Ok(out)
    }

    pub async fn staff_add_block(
        &self,
        starts_at: NaiveDateTime,
        ends_at: NaiveDateTime,
        all_day: bool,
        reason: &str,
        note: &str,
        now: NaiveDateTime,
    ) -> Result<TimeBlock> {
        if ends_at <= starts_at {
            return Err(StoreError::InvalidBlock);
        }
        let block_id = Uuid::new_v4();
        let s_tz = to_central_offset(starts_at);
        let e_tz = to_central_offset(ends_at);
        let now_tz = to_central_offset(now);
        let reason_clean = if reason.trim().is_empty() { "Personal" } else { reason.trim() };
        let note_clean = note.trim();
        let created_by: Option<Uuid> = None;

        let mut conn = self.conn().await?;
        let row = conn
            .query(
                "INSERT INTO hh.time_block (block_id, starts_at, ends_at, all_day, reason, note, created_at, created_by) \
                 OUTPUT INSERTED.block_id, INSERTED.starts_at, INSERTED.ends_at, INSERTED.all_day, INSERTED.reason, INSERTED.note \
                 VALUES (@P1, @P2, @P3, @P4, @P5, @P6, @P7, @P8)",
                &[&block_id, &s_tz, &e_tz, &all_day, &reason_clean, &note_clean, &now_tz, &created_by],
            )
            .await
            .map_err(map_tiberius_err)?
            .into_first_result()
            .await
            .map_err(map_tiberius_err)?
            .into_iter()
            .next()
            .ok_or(StoreError::DatabaseError)?;

        row_to_time_block(&row)
    }

    pub async fn staff_delete_block(&self, block_id: Uuid) -> Result<()> {
        let mut conn = self.conn().await?;
        let res = conn
            .execute("DELETE FROM hh.time_block WHERE block_id = @P1", &[&block_id])
            .await
            .map_err(map_tiberius_err)?;
        if res.total() == 0 {
            return Err(StoreError::UnknownBlock);
        }
        Ok(())
    }

    pub async fn staff_schedule(&self) -> Result<ScheduleInfo> {
        let mut conn = self.conn().await?;
        let hour_rows = conn
            .query(
                "SELECT iso_weekday, opens_at, closes_at, lunch_start, lunch_end \
                 FROM hh.weekly_hours ORDER BY iso_weekday",
                &[],
            )
            .await
            .map_err(map_tiberius_err)?
            .into_first_result()
            .await
            .map_err(map_tiberius_err)?;

        let mut hours = Vec::with_capacity(hour_rows.len());
        for row in hour_rows {
            let iso = row.get::<u8, _>("iso_weekday").unwrap_or(1);
            let opens_at = row
                .get::<NaiveTime, _>("opens_at")
                .map(|t| t.format("%-I:%M %p").to_string())
                .unwrap_or_default();
            let closes_at = row
                .get::<NaiveTime, _>("closes_at")
                .map(|t| t.format("%-I:%M %p").to_string())
                .unwrap_or_default();
            let lunch_start = row
                .get::<NaiveTime, _>("lunch_start")
                .map(|t| t.format("%-I:%M %p").to_string());
            let lunch_end = row
                .get::<NaiveTime, _>("lunch_end")
                .map(|t| t.format("%-I:%M %p").to_string());
            hours.push(WeeklyHourRow {
                iso_weekday: iso,
                day_name: iso_weekday_name(iso).to_string(),
                opens_at,
                closes_at,
                lunch_start,
                lunch_end,
            });
        }

        let rules_row = conn
            .query(
                "SELECT TOP 1 buffer_minutes, step_minutes, min_notice_minutes, max_advance_days \
                 FROM hh.booking_rules",
                &[],
            )
            .await
            .map_err(map_tiberius_err)?
            .into_first_result()
            .await
            .map_err(map_tiberius_err)?
            .into_iter()
            .next()
            .ok_or(StoreError::DatabaseError)?;

        Ok(ScheduleInfo {
            hours,
            buffer_minutes: rules_row.get::<i16, _>("buffer_minutes").unwrap_or(15),
            step_minutes: rules_row.get::<i16, _>("step_minutes").unwrap_or(15),
            min_notice_minutes: rules_row.get::<i32, _>("min_notice_minutes").unwrap_or(360),
            max_advance_days: rules_row.get::<i16, _>("max_advance_days").unwrap_or(365),
        })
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
    let text = row.get::<&str, _>("body").unwrap_or_default().to_string();
    let created_at = row
        .get::<DateTime<FixedOffset>, _>("created_at")
        .map(from_central_offset)
        .ok_or(StoreError::DatabaseError)?;
    let edited_at = row.get::<DateTime<FixedOffset>, _>("edited_at").map(from_central_offset);
    Ok(Note { id, client_id, text, created_at, edited_at })
}

fn row_to_staff_booking(row: &Row) -> Result<StaffBooking> {
    let id = row.get::<Uuid, _>("booking_id").ok_or(StoreError::DatabaseError)?;
    let client_id = row.get::<Uuid, _>("client_id").ok_or(StoreError::DatabaseError)?;
    let starts_at = row
        .get::<DateTime<FixedOffset>, _>("starts_at")
        .map(from_central_offset)
        .ok_or(StoreError::DatabaseError)?;
    let ends_at = row
        .get::<DateTime<FixedOffset>, _>("ends_at")
        .map(from_central_offset)
        .ok_or(StoreError::DatabaseError)?;
    let pay_str = row.get::<&str, _>("payment_state").unwrap_or("Unpaid");
    let payment = if pay_str.eq_ignore_ascii_case("Paid") {
        PaymentStatus::Paid
    } else {
        PaymentStatus::Unpaid
    };
    Ok(StaffBooking {
        id,
        client_id,
        client_name: row.get::<&str, _>("full_name").unwrap_or_default().to_string(),
        service_name: row.get::<&str, _>("service_name").unwrap_or_default().to_string(),
        minutes: row.get::<i16, _>("minutes").unwrap_or_default() as u32,
        start: starts_at,
        end: ends_at,
        price_cents: row.get::<i64, _>("price_cents"),
        status: row.get::<&str, _>("status").unwrap_or_default().to_string(),
        source: row.get::<&str, _>("source").unwrap_or_default().to_string(),
        payment,
        paid_cents: row.get::<i64, _>("paid_cents"),
        tip_cents: row.get::<i64, _>("tip_cents"),
        total_cents: row.get::<i64, _>("total_cents"),
        paid_at: row.get::<DateTime<FixedOffset>, _>("paid_at").map(from_central_offset),
    })
}

fn row_to_time_block(row: &Row) -> Result<TimeBlock> {
    let id = row.get::<Uuid, _>("block_id").ok_or(StoreError::DatabaseError)?;
    let starts_at = row
        .get::<DateTime<FixedOffset>, _>("starts_at")
        .map(from_central_offset)
        .ok_or(StoreError::DatabaseError)?;
    let ends_at = row
        .get::<DateTime<FixedOffset>, _>("ends_at")
        .map(from_central_offset)
        .ok_or(StoreError::DatabaseError)?;
    Ok(TimeBlock {
        id,
        starts_at,
        ends_at,
        all_day: row.get::<bool, _>("all_day").unwrap_or(false),
        reason: row.get::<&str, _>("reason").unwrap_or_default().to_string(),
        note: row.get::<&str, _>("note").unwrap_or_default().to_string(),
    })
}

fn iso_weekday_name(iso: u8) -> &'static str {
    match iso {
        1 => "Monday",
        2 => "Tuesday",
        3 => "Wednesday",
        4 => "Thursday",
        5 => "Friday",
        6 => "Saturday",
        7 => "Sunday",
        _ => "Unknown",
    }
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
        tiberius::error::Error::Server(s) => {
            eprintln!("[mssql] SQL error {}: {}", s.code(), s.message());
            StoreError::DatabaseError
        }
        _ => StoreError::DatabaseUnavailable,
    }
}

#[cfg(test)]
mod db_tests {
    use super::*;

    #[tokio::test]
    #[ignore = "inspect live hh schema"]
    async fn inspect_hh_schema() {
        let env_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.env");
        let _ = dotenvy::from_path(&env_path);
        let url = std::env::var("DATABASE_URL").expect("DATABASE_URL");
        let store = MssqlStore::connect(MssqlConfig {
            database_url: url,
            website_url: "https://healinghideaway.local".into(),
            allow_unpriced: true,
        })
        .await
        .expect("connect");
        let mut conn = store.conn().await.expect("conn");
        let rows = conn
            .query(
                "SELECT TABLE_NAME, COLUMN_NAME, DATA_TYPE \
                 FROM INFORMATION_SCHEMA.COLUMNS \
                 WHERE TABLE_SCHEMA = 'hh' \
                 ORDER BY TABLE_NAME, ORDINAL_POSITION",
                &[],
            )
            .await
            .unwrap()
            .into_first_result()
            .await
            .unwrap();
        let mut cur = String::new();
        for r in rows {
            let t = r.get::<&str, _>("TABLE_NAME").unwrap_or_default();
            let c = r.get::<&str, _>("COLUMN_NAME").unwrap_or_default();
            let dt = r.get::<&str, _>("DATA_TYPE").unwrap_or_default();
            if t != cur {
                cur = t.to_string();
                println!("\n[{cur}]");
            }
            println!("  {c}: {dt}");
        }
    }
}
