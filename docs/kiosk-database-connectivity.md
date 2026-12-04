# Healing Hideaway — Kiosk (Rust) Database Connectivity Guide

Reference for connecting the **Rust / Tauri kiosk** (`PointofSale` repo: `kiosk-core` + `kiosk`) directly to the shared **SQL Server 2025** database.

> **Key rule:** The kiosk and the .NET 10 Blazor website share the same SQL Server database with **no API in between**. The website's `HealingHideaway.Migrations` (DbUp) project owns the schema (`V1`–`V5`). The kiosk **never** runs DDL or alters tables.

---

## 1. SQL Server Login & Permissions (`pos_kiosk`)

The kiosk uses its own least-privilege login (`pos_kiosk`) in the `hh_app` role (read/write `hh.*`, execute `hh.*` functions/procedures, read `hh_history.*`, no `CREATE TABLE` / DDL).

Run once as SQL Server admin:

```sql
CREATE LOGIN pos_kiosk WITH PASSWORD = '<kiosk password>';
```

Then in **`healing_hideaway_dev`**, **`healing_hideaway_test`**, and (at go-live) **`healing_hideaway`**:

```sql
CREATE USER pos_kiosk FOR LOGIN pos_kiosk;
ALTER ROLE hh_app ADD MEMBER pos_kiosk;
```

---

## 2. Connection String & Security

- **Port:** `1433` on the business LAN only (never forwarded to the internet).
- **Encryption:** Always `Encrypt=true`. On the office Linux kiosk, install the SQL Server certificate into the system trust store rather than using `TrustServerCertificate=true` in production. For local dev/test against a self-signed cert, `TrustServerCertificate=true` is fine.
- **Storage:** Store `DATABASE_URL` in ADO.NET format in a **root-only** systemd override on the kiosk (same pattern as `HH_STAFF_PIN`), or `.env` (gitignored) during development—**never** in the repo.

Example ADO.NET connection string (parsed with `tiberius::Config::from_ado_string`):

```text
Server=<sql-server>,1433;Database=healing_hideaway_dev;User Id=pos_kiosk;Password=<kiosk password>;Encrypt=true;TrustServerCertificate=true
```

---

## 3. Rust Crates (`Cargo.toml`)

- **`tiberius`**: `tiberius = { package = "tiberius-ng", version = "...", features = ["chrono", "tds73"] }` *(use `tiberius-ng`, the maintained fork)*
- **`bb8`** (plus a `bb8::ManageConnection` manager for `tiberius-ng`) for async connection pooling
- **`tokio`** with `"net"` feature enabled
- **`tokio-util`** (`compat` for `TcpStream` ↔ `futures` `AsyncRead`/`AsyncWrite`)
- **`chrono`** + **`chrono-tz`** (`America/Chicago`)
- **`uuid`** (for `UNIQUEIDENTIFIER` ↔ `uuid::Uuid`)
- **`sha2`** + **`rand`** (for generating 32-byte base64url appointment tokens and hashing to `BINARY(32)`)

---

## 4. Types & Time Zone Rules

| Concept | SQL Server type | Rust type / rule |
|---|---|---|
| Timestamps | `DATETIMEOFFSET(0)` | **Central time (`America/Chicago`)**, never UTC. Convert `NaiveDateTime` ↔ `DateTime<Tz>` at the `MssqlStore` boundary using `chrono_tz::America::Chicago`. A SQL `CHECK` rejects non-Central offsets. |
| Money | `BIGINT` | Integer **cents** (`i64`). Never floats. Totals (`paid_cents + tip_cents`) are derived, never stored. |
| IDs | `UNIQUEIDENTIFIER` | `uuid::Uuid` (services use `INT` / `i32`). |
| Tokens | `BINARY(32)` | Generate 32 random bytes → base64url string for the QR URL (`/appointment/{token}`); store **only** `SHA256(token.as_bytes())`. |
| Phone / Email | `VARCHAR(15)` / `NVARCHAR(254)` | Normalize phone to digits (`7+` digits). Per current business rules, require **both** phone and email on booking. |

---

## 5. SQL Contract for `MssqlStore`

### Public / Booking Flow (Length → Time → Treatment → Details)

1. **Menu (cache ~60 seconds):**
   - `SELECT service_id, name, description, sort_order, minutes, price_cents FROM hh.v_service_menu ORDER BY sort_order, minutes`
   - `price_cents` `NULL` means `[PRICE]` (unpriced).
2. **Month availability (never cache):**
   - `SELECT day_date, day_status, open_count FROM hh.fn_month_days(@P1, @P2, @P3, @P4)`
   - Parameters: `@year (SMALLINT)`, `@month (TINYINT)`, `@minutes (SMALLINT)`, `@now (DATETIMEOFFSET(0)` in Central time).
   - `day_status`: `'Past' | 'Closed' | 'Open' | 'Limited' | 'Full'`.
3. **Day slots (never cache):**
   - `SELECT start_time, starts_at, ends_at, is_open FROM hh.fn_day_slots(@P1, @P2, @P3) ORDER BY start_time`
   - Parameters: `@date (DATE)`, `@minutes (SMALLINT)`, `@now (DATETIMEOFFSET(0)` in Central time).
   - Show unavailable slots (`is_open = false`) as `"Unavailable"` only—never expose client names or block reasons.
4. **Create booking (atomic transaction in SQL):**
   - `EXEC hh.usp_create_booking @client_name, @phone_digits, @email, @service_id, @minutes, @starts_at, @source, @token_hash, @allow_unpriced, @now, @booking_id OUTPUT`
   - Always pass `@source = 'Kiosk'`.
   - Map SQL `THROW` error numbers:
     - `50001` (`slot_taken`), `50004` (`slot_blocked`), `50007` (`slot_not_offered`) → `"That time was just taken. Please pick another."` and reload slots
     - `50002` (`service_not_offered`) → reload menu
     - `50003` (`price_not_set`) → unavailable unless `@allow_unpriced = 1` in dev
     - `50005` (`contact_required`) → require phone & email
     - `50006` (`booking_rules_missing`) → configuration error
5. **Done QR code:**
   - Point to `https://<website-domain>/appointment/{token}` (the website serves the appointment details and `.ics` / Google Calendar links).

### Kiosk Check Out (`CO1-Find`, `CO2-Visit`)

- Query `hh.booking` joined to `hh.client` for **today's** active (`status = 'Booked'`) visit matching `phone_digits` or `email`.
- Display **only** the client's first name, treatment, length, time, and amount due (`price_cents`).

### Staff Screens (behind kiosk PIN `HH_STAFF_PIN`)

- **Today / Calendar / Client bookings:** `hh.v_booking_staff`
- **To mark paid:** `hh.v_to_record`
- **Clients list:** `hh.v_client_summary`
- **Private notes:** `hh.client_note` (CRUD)
- **Blocks:** `hh.time_block` (insert/delete; check overlaps on `hh.v_booking_staff` to warn staff before saving)
- **Schedule (read-only):** `hh.weekly_hours`, `hh.booking_rules`
- **Record / edit payment:** `EXEC hh.usp_record_payment @booking_id, @paid_cents, @tip_cents, @recorded_by`
  - Errors: `50010` (`booking_not_found`), `50011` (`invalid_payment`).
  - Note: on the kiosk, `recorded_by` can be `NULL` (or Lindsey's `staff_user_id` if using `hh.staff_user`).

---

## 6. Current Database Rules (`V5__business_details.sql`)

The database is already seeded with Lindsey's real rules:
- **Treatments:** `Massage` (30 min `$45`, 60 min `$75`, 90 min `$100`), `Lymphatic Drainage` (60 min `$100`, 90 min `$120`).
- **Hours:** Mon, Wed, Sat, Sun `9:00 AM – 5:00 PM` (no lunch break); Tue, Thu, Fri closed.
- **Booking rules:** `15`-min start grid, `15`-min buffer between clients, `6`-hour minimum notice (`360` min), `1`-year max advance (`365` days).

---

## 7. Failure Handling & Testing

- **If SQL Server is unreachable:** Show `"Can't connect right now"` and disable booking/checkout—never fall back to an in-memory store in production.
- **Reference test (Phase 5.4):** Keep `kiosk-core`'s existing Rust availability functions and add an integration test (gated on `HH_TEST_CONNECTION`) comparing `slots_for_day` against `hh.fn_day_slots` across several days.
