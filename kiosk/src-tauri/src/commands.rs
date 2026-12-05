//! What the UI can call. Thin wrappers: read the Central-time clock, call `kiosk-core`,
//! and turn errors into the on-screen message.
//! All booking and staff rules live in `kiosk-core`.
//!
//! Client-facing commands never return client details or notes.
//! Every `staff_*` command except sign-in needs the token from `staff_sign_in`.

use chrono::{NaiveDate, NaiveDateTime, Utc};
use chrono_tz::America;
use kiosk_core::StoreError;
use kiosk_core::domain::{
    BookingConfirmation, CheckoutVisit, ClientDetails, ClientRecord, ClientSummary, DayAvailability, Note,
    ScheduleInfo, Service, Slot, StaffBooking, TimeBlock, ToRecordBooking,
};
use tauri::{AppHandle, State};
use uuid::Uuid;

use crate::{AppState, StaffGate, StoreBackend};

pub fn now_central() -> NaiveDateTime {
    Utc::now().with_timezone(&America::Chicago).naive_local()
}

fn unavailable_err() -> String {
    StoreError::DatabaseUnavailable.to_string()
}

#[tauri::command]
pub async fn list_services(state: State<'_, AppState>) -> Result<Vec<Service>, String> {
    match &state.0 {
        StoreBackend::Mssql(db) => db.list_services().await.map_err(|e| e.to_string()),
        #[cfg(debug_assertions)]
        StoreBackend::Memory(m) => Ok(m.lock().unwrap().services.clone()),
        StoreBackend::Unavailable => Err(unavailable_err()),
    }
}

#[tauri::command]
pub async fn day_slots(state: State<'_, AppState>, date: NaiveDate, minutes: u32) -> Result<Vec<Slot>, String> {
    let now = now_central();
    match &state.0 {
        StoreBackend::Mssql(db) => db.day_slots(date, minutes, now).await.map_err(|e| e.to_string()),
        #[cfg(debug_assertions)]
        StoreBackend::Memory(m) => Ok(m.lock().unwrap().day_slots(date, minutes, now)),
        StoreBackend::Unavailable => Err(unavailable_err()),
    }
}

#[tauri::command]
pub async fn month_days(
    state: State<'_, AppState>,
    year: i32,
    month: u32,
    minutes: u32,
) -> Result<Vec<DayAvailability>, String> {
    let now = now_central();
    match &state.0 {
        StoreBackend::Mssql(db) => db.month_days(year, month, minutes, now).await.map_err(|e| e.to_string()),
        #[cfg(debug_assertions)]
        StoreBackend::Memory(m) => Ok(m.lock().unwrap().month_days(year, month, minutes, now)),
        StoreBackend::Unavailable => Err(unavailable_err()),
    }
}

/// Confirms the booking immediately, as Unpaid.
#[tauri::command]
pub async fn create_booking(
    state: State<'_, AppState>,
    service_id: u32,
    minutes: u32,
    date: NaiveDate,
    start: String,
    client: ClientDetails,
) -> Result<BookingConfirmation, String> {
    let now = now_central();
    match &state.0 {
        StoreBackend::Mssql(db) => db
            .create_booking(service_id, minutes, date, &start, client, now)
            .await
            .map_err(|e| e.to_string()),
        #[cfg(debug_assertions)]
        StoreBackend::Memory(m) => m
            .lock()
            .unwrap()
            .create_booking(service_id, minutes, date, &start, client, now)
            .map_err(|e| e.to_string()),
        StoreBackend::Unavailable => Err(unavailable_err()),
    }
}

/// Client-facing Check Out lookup for today's active visit.
#[tauri::command]
pub async fn find_checkout_visit(
    state: State<'_, AppState>,
    contact: String,
) -> Result<Option<CheckoutVisit>, String> {
    let now = now_central();
    match &state.0 {
        StoreBackend::Mssql(db) => db.find_checkout_visit(&contact, now).await.map_err(|e| e.to_string()),
        #[cfg(debug_assertions)]
        StoreBackend::Memory(_) => Ok(None),
        StoreBackend::Unavailable => Err(unavailable_err()),
    }
}

// ---- Staff only ----

/// Checks the staff session; locks only the staff gate, briefly.
fn authorize(gate: &State<'_, StaffGate>, token: &str) -> Result<(), String> {
    gate.0.lock().unwrap().authorize(token, now_central()).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn staff_pin_configured(gate: State<'_, StaffGate>) -> bool {
    gate.0.lock().unwrap().is_configured()
}

/// Checks the PIN and returns a session token for the other staff commands.
#[tauri::command]
pub fn staff_sign_in(gate: State<'_, StaffGate>, pin: String) -> Result<String, String> {
    gate.0.lock().unwrap().sign_in(&pin, now_central()).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn staff_sign_out(gate: State<'_, StaffGate>, token: String) {
    gate.0.lock().unwrap().sign_out(&token);
}

/// Closes the app. Under the kiosk's systemd service this restarts it fresh.
#[tauri::command]
pub fn staff_close_app(app: AppHandle, gate: State<'_, StaffGate>, token: String) -> Result<(), String> {
    authorize(&gate, &token)?;
    app.exit(0);
    Ok(())
}

#[tauri::command]
pub async fn staff_clients(
    state: State<'_, AppState>,
    gate: State<'_, StaffGate>,
    token: String,
    query: String,
) -> Result<Vec<ClientSummary>, String> {
    authorize(&gate, &token)?;
    let now = now_central();
    match &state.0 {
        StoreBackend::Mssql(db) => db.list_clients(&query, now).await.map_err(|e| e.to_string()),
        #[cfg(debug_assertions)]
        StoreBackend::Memory(m) => Ok(m.lock().unwrap().list_clients(&query, now)),
        StoreBackend::Unavailable => Err(unavailable_err()),
    }
}

#[tauri::command]
pub async fn staff_client(
    state: State<'_, AppState>,
    gate: State<'_, StaffGate>,
    token: String,
    client_id: Uuid,
) -> Result<ClientRecord, String> {
    authorize(&gate, &token)?;
    match &state.0 {
        StoreBackend::Mssql(db) => db.client_record(client_id).await.map_err(|e| e.to_string()),
        #[cfg(debug_assertions)]
        StoreBackend::Memory(m) => m.lock().unwrap().client_record(client_id).map_err(|e| e.to_string()),
        StoreBackend::Unavailable => Err(unavailable_err()),
    }
}

#[tauri::command]
pub async fn staff_add_note(
    state: State<'_, AppState>,
    gate: State<'_, StaffGate>,
    token: String,
    client_id: Uuid,
    text: String,
) -> Result<Note, String> {
    authorize(&gate, &token)?;
    let now = now_central();
    match &state.0 {
        StoreBackend::Mssql(db) => db.add_note(client_id, &text, now).await.map_err(|e| e.to_string()),
        #[cfg(debug_assertions)]
        StoreBackend::Memory(m) => m.lock().unwrap().add_note(client_id, &text, now).map_err(|e| e.to_string()),
        StoreBackend::Unavailable => Err(unavailable_err()),
    }
}

#[tauri::command]
pub async fn staff_edit_note(
    state: State<'_, AppState>,
    gate: State<'_, StaffGate>,
    token: String,
    note_id: Uuid,
    text: String,
) -> Result<Note, String> {
    authorize(&gate, &token)?;
    let now = now_central();
    match &state.0 {
        StoreBackend::Mssql(db) => db.edit_note(note_id, &text, now).await.map_err(|e| e.to_string()),
        #[cfg(debug_assertions)]
        StoreBackend::Memory(m) => m.lock().unwrap().edit_note(note_id, &text, now).map_err(|e| e.to_string()),
        StoreBackend::Unavailable => Err(unavailable_err()),
    }
}

#[tauri::command]
pub async fn staff_delete_note(
    state: State<'_, AppState>,
    gate: State<'_, StaffGate>,
    token: String,
    note_id: Uuid,
) -> Result<(), String> {
    authorize(&gate, &token)?;
    match &state.0 {
        StoreBackend::Mssql(db) => db.delete_note(note_id).await.map_err(|e| e.to_string()),
        #[cfg(debug_assertions)]
        StoreBackend::Memory(m) => m.lock().unwrap().delete_note(note_id).map_err(|e| e.to_string()),
        StoreBackend::Unavailable => Err(unavailable_err()),
    }
}

/// After Lindsey takes payment on her mobile device.
#[tauri::command]
pub async fn staff_mark_paid(
    state: State<'_, AppState>,
    gate: State<'_, StaffGate>,
    token: String,
    booking_id: Uuid,
    paid_cents: Option<i64>,
    tip_cents: Option<i64>,
) -> Result<(), String> {
    authorize(&gate, &token)?;
    let now = now_central();
    match &state.0 {
        StoreBackend::Mssql(db) => {
            let paid = match paid_cents {
                Some(p) => p,
                None => db.booking_price_cents(booking_id).await.map_err(|e| e.to_string())?.unwrap_or(0),
            };
            db.mark_paid(booking_id, paid, tip_cents.unwrap_or(0)).await.map_err(|e| e.to_string())
        }
        #[cfg(debug_assertions)]
        StoreBackend::Memory(m) => m.lock().unwrap().mark_paid(booking_id, now).map_err(|e| e.to_string()),
        StoreBackend::Unavailable => Err(unavailable_err()),
    }
}

#[tauri::command]
pub async fn staff_bookings(
    state: State<'_, AppState>,
    gate: State<'_, StaffGate>,
    token: String,
    from_date: NaiveDate,
    to_date: NaiveDate,
) -> Result<Vec<StaffBooking>, String> {
    authorize(&gate, &token)?;
    match &state.0 {
        StoreBackend::Mssql(db) => db.staff_bookings(from_date, to_date).await.map_err(|e| e.to_string()),
        #[cfg(debug_assertions)]
        StoreBackend::Memory(_) => Ok(Vec::new()),
        StoreBackend::Unavailable => Err(unavailable_err()),
    }
}

#[tauri::command]
pub async fn staff_to_record(
    state: State<'_, AppState>,
    gate: State<'_, StaffGate>,
    token: String,
) -> Result<Vec<ToRecordBooking>, String> {
    authorize(&gate, &token)?;
    match &state.0 {
        StoreBackend::Mssql(db) => db.staff_to_record().await.map_err(|e| e.to_string()),
        #[cfg(debug_assertions)]
        StoreBackend::Memory(_) => Ok(Vec::new()),
        StoreBackend::Unavailable => Err(unavailable_err()),
    }
}

#[tauri::command]
pub async fn staff_blocks(
    state: State<'_, AppState>,
    gate: State<'_, StaffGate>,
    token: String,
    from_date: NaiveDate,
) -> Result<Vec<TimeBlock>, String> {
    authorize(&gate, &token)?;
    match &state.0 {
        StoreBackend::Mssql(db) => db.staff_blocks(from_date).await.map_err(|e| e.to_string()),
        #[cfg(debug_assertions)]
        StoreBackend::Memory(_) => Ok(Vec::new()),
        StoreBackend::Unavailable => Err(unavailable_err()),
    }
}

#[tauri::command]
pub async fn staff_block_overlaps(
    state: State<'_, AppState>,
    gate: State<'_, StaffGate>,
    token: String,
    starts_at: NaiveDateTime,
    ends_at: NaiveDateTime,
) -> Result<Vec<StaffBooking>, String> {
    authorize(&gate, &token)?;
    match &state.0 {
        StoreBackend::Mssql(db) => db
            .staff_block_overlaps(starts_at, ends_at)
            .await
            .map_err(|e| e.to_string()),
        #[cfg(debug_assertions)]
        StoreBackend::Memory(_) => Ok(Vec::new()),
        StoreBackend::Unavailable => Err(unavailable_err()),
    }
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn staff_add_block(
    state: State<'_, AppState>,
    gate: State<'_, StaffGate>,
    token: String,
    starts_at: NaiveDateTime,
    ends_at: NaiveDateTime,
    all_day: bool,
    reason: String,
    note: String,
) -> Result<TimeBlock, String> {
    authorize(&gate, &token)?;
    let now = now_central();
    match &state.0 {
        StoreBackend::Mssql(db) => db
            .staff_add_block(starts_at, ends_at, all_day, &reason, &note, now)
            .await
            .map_err(|e| e.to_string()),
        #[cfg(debug_assertions)]
        StoreBackend::Memory(_) => Err("Time blocks require SQL Server".into()),
        StoreBackend::Unavailable => Err(unavailable_err()),
    }
}

#[tauri::command]
pub async fn staff_delete_block(
    state: State<'_, AppState>,
    gate: State<'_, StaffGate>,
    token: String,
    block_id: Uuid,
) -> Result<(), String> {
    authorize(&gate, &token)?;
    match &state.0 {
        StoreBackend::Mssql(db) => db.staff_delete_block(block_id).await.map_err(|e| e.to_string()),
        #[cfg(debug_assertions)]
        StoreBackend::Memory(_) => Err("Time blocks require SQL Server".into()),
        StoreBackend::Unavailable => Err(unavailable_err()),
    }
}

#[tauri::command]
pub async fn staff_schedule(
    state: State<'_, AppState>,
    gate: State<'_, StaffGate>,
    token: String,
) -> Result<ScheduleInfo, String> {
    authorize(&gate, &token)?;
    match &state.0 {
        StoreBackend::Mssql(db) => db.staff_schedule().await.map_err(|e| e.to_string()),
        #[cfg(debug_assertions)]
        StoreBackend::Memory(_) => Err("Schedule requires SQL Server".into()),
        StoreBackend::Unavailable => Err(unavailable_err()),
    }
}
