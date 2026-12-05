use chrono::{NaiveDate, NaiveDateTime};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceOption {
    pub minutes: u32, // 30, 60 or 90
    pub price_cents: Option<i64>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Service {
    pub id: u32,
    pub name: String,
    pub description: String,
    pub options: Vec<ServiceOption>,
}

/// Clients only ever see these two states, never who booked a slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SlotStatus {
    Open,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Slot {
    pub start: String, // "16:00" (24h, sent back when booking)
    pub label: String, // "4:00 PM"
    pub status: SlotStatus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DayStatus {
    Past,
    Closed,
    Open,
    Limited, // 1–2 open slots ("2 left")
    Full,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DayAvailability {
    pub date: NaiveDate,
    pub status: DayStatus,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientDetails {
    pub name: String,
    pub phone: String,
    pub email: String,
}

/// Payment is taken outside the app (on Lindsey's mobile device).
/// Staff flip Unpaid → Paid by hand; nothing in the app charges a card.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PaymentStatus {
    Unpaid,
    Paid,
}

#[derive(Clone, Debug)]
pub struct Booking {
    pub id: Uuid,
    pub service_id: u32,
    pub minutes: u32,
    pub start: NaiveDateTime,
    pub price_cents: i64, // snapshot at booking time
    pub client_id: Uuid,  // details live on the Client, never sent to slot queries
    pub payment: PaymentStatus,
    pub paid_at: Option<NaiveDateTime>,
}

/// What the Done screen shows. No client details.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookingConfirmation {
    pub id: Uuid,
    pub service_name: String,
    pub minutes: u32,
    pub date: NaiveDate,
    pub start_label: String, // "4:00 PM"
    pub price_cents: Option<i64>,
    pub appointment_url: Option<String>,
}

// ---- Staff-only types. Never returned by a client-facing command. ----

/// One person, built from their bookings (matched by phone or email).
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Client {
    pub id: Uuid,
    pub name: String,
    pub phone: String,
    pub email: String,
}

/// Private staff note about a client. Clients never see these.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub id: Uuid,
    pub client_id: Uuid,
    pub text: String,
    pub created_at: NaiveDateTime,
    pub edited_at: Option<NaiveDateTime>,
}

/// A booking as staff see it.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookingView {
    pub id: Uuid,
    pub service_name: String,
    pub minutes: u32,
    pub start: NaiveDateTime,
    pub price_cents: Option<i64>,
    pub payment: PaymentStatus,
    pub paid_at: Option<NaiveDateTime>,
}

/// A row in the staff client list.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientSummary {
    pub id: Uuid,
    pub name: String,
    pub phone: String,
    pub email: String,
    pub bookings: usize,
    pub unpaid: usize,
    pub notes: usize,
    pub next_visit: Option<NaiveDateTime>,
}

/// Everything staff see on one client's page.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientRecord {
    pub client: Client,
    pub bookings: Vec<BookingView>, // newest first
    pub notes: Vec<Note>,           // newest first
}

/// Client-facing Check Out summary (first name, treatment, length, time, amount due).
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckoutVisit {
    pub booking_id: Uuid,
    pub first_name: String,
    pub service_name: String,
    pub minutes: u32,
    pub start_label: String,
    pub price_cents: Option<i64>,
}

/// Staff Today / Calendar booking row from `hh.v_booking_staff`.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StaffBooking {
    pub id: Uuid,
    pub client_id: Uuid,
    pub client_name: String,
    pub service_name: String,
    pub minutes: u32,
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    pub price_cents: Option<i64>,
    pub status: String,
    pub source: String,
    pub payment: PaymentStatus,
    pub paid_cents: Option<i64>,
    pub tip_cents: Option<i64>,
    pub total_cents: Option<i64>,
    pub paid_at: Option<NaiveDateTime>,
}

/// Unpaid booking waiting to be recorded from `hh.v_to_record`.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToRecordBooking {
    pub id: Uuid,
    pub client_id: Uuid,
    pub client_name: String,
    pub service_name: String,
    pub minutes: u32,
    pub start: NaiveDateTime,
    pub price_cents: Option<i64>,
}

/// Personal / time-off block from `hh.time_block`.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TimeBlock {
    pub id: Uuid,
    pub starts_at: NaiveDateTime,
    pub ends_at: NaiveDateTime,
    pub all_day: bool,
    pub reason: String,
    pub note: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WeeklyHourRow {
    pub iso_weekday: u8,
    pub day_name: String,
    pub opens_at: String,
    pub closes_at: String,
    pub lunch_start: Option<String>,
    pub lunch_end: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleInfo {
    pub hours: Vec<WeeklyHourRow>,
    pub buffer_minutes: i16,
    pub step_minutes: i16,
    pub min_notice_minutes: i32,
    pub max_advance_days: i16,
}
