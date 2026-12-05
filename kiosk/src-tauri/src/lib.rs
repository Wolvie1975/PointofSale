mod commands;

use std::sync::Mutex;

use kiosk_core::mssql::{MssqlConfig, MssqlStore};
use kiosk_core::staff::StaffAuth;
use kiosk_core::store::Store;

pub enum StoreBackend {
    Mssql(MssqlStore),
    #[cfg(debug_assertions)]
    Memory(Mutex<Store>),
    Unavailable,
}

/// The app's single store backend (SQL Server in production; optional in-memory in dev without DATABASE_URL).
pub struct AppState(pub StoreBackend);

/// Staff PIN check and session (client notes, mark paid, close app).
pub struct StaffGate(pub Mutex<StaffAuth>);

/// The staff PIN comes from the `HH_STAFF_PIN` environment variable (4–8 digits),
/// so it's never in the code or the repo. Dev builds fall back to "0000" for
/// testing; release builds with no PIN set have no staff area.
fn staff_pin() -> Option<String> {
    std::env::var("HH_STAFF_PIN").ok().or_else(|| cfg!(debug_assertions).then(|| "0000".to_string()))
}

fn init_backend() -> StoreBackend {
    if let Ok(database_url) = std::env::var("DATABASE_URL")
        && !database_url.trim().is_empty()
    {
        let website_url =
            std::env::var("HH_WEBSITE_URL").unwrap_or_else(|_| "https://healinghideaway.local".to_string());
        let cfg = MssqlConfig {
            database_url,
            website_url,
            allow_unpriced: cfg!(debug_assertions),
        };
        return match tauri::async_runtime::block_on(MssqlStore::connect(cfg)) {
            Ok(store) => StoreBackend::Mssql(store),
            Err(e) => {
                eprintln!("[kiosk] Failed to initialize SQL Server pool: {e}");
                StoreBackend::Unavailable
            }
        };
    }

    #[cfg(debug_assertions)]
    {
        eprintln!("[kiosk] DATABASE_URL not set; using in-memory POC store (dev only)");
        let mut store = Store::seed();
        store.add_sample_data(commands::now_central());
        StoreBackend::Memory(Mutex::new(store))
    }
    #[cfg(not(debug_assertions))]
    {
        eprintln!("[kiosk] DATABASE_URL not set in release build");
        StoreBackend::Unavailable
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = dotenvy::dotenv();
    let backend = init_backend();

    tauri::Builder::default()
        .manage(AppState(backend))
        .manage(StaffGate(Mutex::new(StaffAuth::new(staff_pin()))))
        .invoke_handler(tauri::generate_handler![
            commands::list_services,
            commands::day_slots,
            commands::month_days,
            commands::create_booking,
            commands::find_checkout_visit,
            commands::staff_pin_configured,
            commands::staff_sign_in,
            commands::staff_sign_out,
            commands::staff_close_app,
            commands::staff_clients,
            commands::staff_client,
            commands::staff_add_note,
            commands::staff_edit_note,
            commands::staff_delete_note,
            commands::staff_mark_paid,
            commands::staff_bookings,
            commands::staff_to_record,
            commands::staff_blocks,
            commands::staff_block_overlaps,
            commands::staff_add_block,
            commands::staff_delete_block,
            commands::staff_schedule,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Healing Hideaway kiosk");
}
