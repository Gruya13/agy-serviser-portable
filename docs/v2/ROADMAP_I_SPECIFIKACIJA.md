# AGY Serviser v2 — Plan rada i specifikacija (Roadmap)

**Status:** Faza 1 i Faza 3.1 (GUI + Windows CI build) implementirane; čeka se ServiceHub v2 za Fazu 2
**Datum:** 31.12.2026.
**Povezana odluka:** [`wiki/decisions/ADR-0005-rust-harness-server-ai-proxy-and-zero-secret-usb.md`](../../wiki/decisions/ADR-0005-rust-harness-server-ai-proxy-and-zero-secret-usb.md)
**Ugovor protokola:** [`docs/v2/PROTOCOL_V2.md`](./PROTOCOL_V2.md)
**Specifikacija servera:** [`docs/v2/SERVICEHUB_INTEGRATION_SPEC.md`](./SERVICEHUB_INTEGRATION_SPEC.md)

---

## 1. Ciljevi i granice repozitorijuma

Cilj v2 redizajna je prelazak sa prenosivog PowerShell/`agy.exe` rešenja na **100% Read-Only, Zero-Secret USB** alat pisan u **Rust-u**, koji sa centralnim **ServiceHub** serverom komunicira isključivo preko formalnog HTTP REST + WebSocket ugovora.

### Granice odgovornosti (strogo odvajanje)
- **`AGY Serviser` repozitorijum (klijentska strana):**
  - Rust Cargo workspace (`serviser-core`, `serviser-cli`, `serviser-gui`, `serviser-mock-hub`).
  - LAN discovery, fail-closed provera kanala (`production`/`staging`), hardverski fingerprint, Pairing klijent, WebSocket klijent, bezbedni hibridni izvršilac alata i offline-export mod.
  - **Ne sadrži** server logiku, bazu podataka, AI API ključeve niti cross-repo importe.
- **`ServiceHub` repozitorijum (serverska strana):**
  - Baza podataka (uređaji, dosije, sesije, poruke, pairing, AI slotovi, audit log).
  - HTTP REST + WebSocket v2 endpointi i Pairing/Technician Web UI.
  - Pluggable AI Gateway (početno CLI + MCP Bridge adapter, kasnije direktni API / Ollama adapter).
  - Account / Slot Orchestrator za paralelan rad više servisera.
- **Paralelni razvoj:** Postojeći v1 tok (`Start-ServisAI.ps1`, `bin\agy.exe`, `scripts/*.ps1`) ostaje **netaknut i potpuno operativan** sve do završetka Faze 3.

---

## 2. Ciljna struktura Rust Cargo Workspace-a i USB medijuma

### 2.1 Struktura repozitorijuma (nova `v2/` ili root workspace u Fazi 1)

```text
Cargo.toml
crates/
├── serviser-core/          # Zajedničko jezgro (bez UI zavisnosti)
│   └── src/
│       ├── config.rs       # Javni config.toml (production/staging kanali, portovi)
│       ├── discovery.rs    # LAN UDP auto-discovery (:8888 / :8889) + static URL fallback
│       ├── health.rs       # Fail-closed provera /api/v2/health i X-Environment
│       ├── hardware.rs     # Očitavanje SMBIOS serial, UUID, CPU, RAM, diskova, MAC
│       ├── pairing.rs      # /api/v2/pairing/init, polling, switch-technician handoff
│       ├── ws_client.rs    # WebSocket sesija, seq praćenje, reconnect, heartbeat
│       ├── protocol.rs     # Serde tipovi usklađeni sa PROTOCOL_V2.md
│       ├── tools/          # Hibridni Tool Executor
│       │   ├── mod.rs      # Registracija alata, sync vs async_job izvršavanje
│       │   ├── safety.rs   # Hard-block filter destruktivnih komandi
│       │   └── builtin.rs  # Ugrađene PS skripte (include_str!) -> kasnije nativni Rust
│       └── offline.rs      # Eksplicitni lokalni export izveštaja kad nema LAN-a
├── serviser-cli/           # Terminal TUI (ratatui) — radi i u Safe Mode-u
├── serviser-gui/           # Desktop GUI (egui / eframe) — 1 .exe, bez WebView2
└── serviser-mock-hub/      # Lokalni mock server za E2E testiranje u Fazi 1
```

### 2.2 Ciljna struktura Read-Only USB medijuma (v2)

```text
USB:\
├── serviser-cli.exe        # ~5–15 MB samostalni binarni fajl (CLI/TUI)
├── serviser-gui.exe        # ~10–20 MB samostalni binarni fajl (egui GUI)
└── config.toml             # Javna konfiguracija: production/staging portovi i static URL-ovi
```

> [!IMPORTANT]
> Na v2 USB medijumu **nema** foldera `data\accounts\`, `devices\`, `pending_sync\`, `secrets.local.json`, ni `bin\agy.exe`. USB može biti fizički zaključan (hardware write-protect).

---

## 3. Detaljan plan rada po fazama

### Faza 0 — Arhitektura i formalni ugovor ✅ (završeno)
- [x] Doneta i dokumentovana arhitektonska odluka [`ADR-0005`](../../wiki/decisions/ADR-0005-rust-harness-server-ai-proxy-and-zero-secret-usb.md).
- [x] Napisan formalni HTTP REST + WebSocket ugovor [`PROTOCOL_V2.md`](./PROTOCOL_V2.md).
- [x] Napisana integraciona specifikacija za `ServiceHub` [`SERVICEHUB_INTEGRATION_SPEC.md`](./SERVICEHUB_INTEGRATION_SPEC.md).
- [x] Napisan operativni roadmap i test matrica (ovaj dokument).

---

### Faza 1 — `AGY Serviser`: Rust Workspace, `serviser-core`, `serviser-cli` i `serviser-mock-hub` ✅ (završeno)
- [x] **1.1 Inicijalizacija Cargo Workspace-a**
  - Podesiti `Cargo.toml` sa članovima `serviser-core`, `serviser-cli`, `serviser-gui`, `serviser-mock-hub`.
  - Podesiti Windows cross-compile / release build profil (`x86_64-pc-windows-msvc` u GitHub Actions `windows-latest`, LTO, strip) za mali samostalni `.exe`.
- [x] **1.2 Konfiguracija, LAN Discovery i Fail-Closed provera**
  - Implementirati učitavanje javnog `config.toml` sa podrškom za kanale `production` (`:8888`) i `staging` (`:8889`), plus CLI flag `--channel`.
  - Implementirati UDP auto-discovery sa fallback-om na statički LAN URL.
  - Implementirati `GET /api/v2/health` fail-closed proveru zaglavlja `X-Environment` (blokirati rad na `409 Conflict` / `401` / `403` ili pri neslaganju okruženja).
- [x] **1.3 Hardverski fingerprint (`TK-002` usklađen)**
  - Očitavanje svih 8 `TK-002` komponenti: proizvođač, model, `serial_number` (uz `is_generic_serial` i zabranu prepisivanja validnog SN placeholderom), `smbios_uuid` (sa odbacivanjem generičkih UUID-ova), `baseboard_serial`, `baseboard_product`, `bios_version`, `cpu`, `ram_gb`, `gpu`, `battery`, verzija OS-a, lista diskova **bez serijskog broja diska** i fizičke `mac_addresses` (uz `shared_mac` zaštitu na serveru).
  - Označiti generičke serijske brojeve (npr. `To be filled by O.E.M.`, `Default string`, `None`, prazno) zastavicom `is_generic_serial: true` kako bi ServiceHub Pairing UI istakao potrebu za ručnim povezivanjem.
- [x] **1.4 Pairing klijent i upravljanje sesijom u RAM-u**
  - `POST /api/v2/pairing/init` -> prikaz kratkog koda (npr. `TK-4829`) dok se ne odobri.
  - Polling `GET /api/v2/pairing/{poll_id}/status` uz rukovanje stanjima `pending`, `approved` (kanonski `device_id` formata `dev_<12 hex>` i `work_order_id` `WO-...`), `rejected`, `expired`.
  - `session_token` čuvati **isključivo u RAM-u** (nikada na disk ili USB); obezbediti zeroize pri zatvaranju.
  - Implementirati `POST /api/v2/sessions/{session_id}/switch-technician` tok za primopredaju sesije drugom serviseru.
- [x] **1.5 WebSocket klijent (`ws_client`)**
  - Autentifikacija sa `Authorization: Bearer <session_token>`.
  - Praćenje sekvencijalnih brojeva (`seq`), automatski `reconnect` sa `resume_from_seq` i `heartbeat`.
  - Idempotentna mapa izvršenih `tool_call_id` vrednosti (sprečava dvostruko izvršavanje alata pri prekidu mreže).
  - Rukovanje svim porukama definisanim u `PROTOCOL_V2.md` (`queue_status`, `slot_failover`, `assistant_delta`, `tool_call`, `tool_approval_request`, `checkpoint_saved`, `technician_switched`, `error`).
- [x] **1.6 Hibridni Tool Executor i bezbednosni filter**
  - Ugraditi postojeće read-only PowerShell skripte iz `scripts/` preko `include_str!` za Fazu 1: `Get-DeviceInfo.ps1`, `Get-DiskHealth.ps1`, `Get-EventLogTriage.ps1`, `Get-MinidumpReport.ps1`, `Test-SystemIntegrity.ps1`, `Find-SuspiciousAutoruns.ps1`.
  - Podržati oba režima izvršavanja: `sync` (brzi alati) i `async_job` (dugotrajni alati kao `sfc`/`dism` sa strimovanjem `tool_progress` i otkazivanjem na `cancel_turn`).
  - Implementirati `run_command` sa determinističkim **hard-block filterom** za destruktivne komande (npr. `format`, `diskpart clean`, `reg delete`, `Remove-Item -Recurse` na kritičnim putanjama, `bcdedit /delete`, `cipher /w`) i obaveznim korisničkim odobrenjem pre svakog izvršavanja.
  - Implementirati **offline-export mod** (samo lokalno pokretanje ugrađenih read-only dijagnostika i eksplicitno čuvanje Markdown izveštaja kad LAN nije dostupan).
- [x] **1.7 `serviser-cli` (`ratatui` TUI)**
  - Fiksna statusna traka: uređaj, aktivan serviser, kanal (`PROD`/`STAGING`), status veze, pozicija u redu čekanja / failover info.
  - Čist chat prozor sa streaming odgovorima bez skakanja bafera.
  - Jasni modalni prozor za Pairing kod i modal za odobravanje/odbijanje `run_command` komandi.
  - Komande za promenu servisera (`Switch Technician`), pregled statusa aktivnog async posla i bezbedan izlaz.
- [x] **1.8 `serviser-mock-hub` i E2E testovi u repozitorijumu**
  - Implementirati mock HTTP + WS v2 server koji simulira: pairing odobravanje, `queue_status` (red čekanja), `slot_failover`, `sync` i `async_job` tool pozive, `tool_approval_request`, `switch-technician` i namerne prekide WS veze za testiranje `reconnect` logike.
  - Napisati unit i integracione testove za `safety.rs` (hard-block), `protocol.rs` (serijalizacija), `ws_client.rs` (reconnect + idempotentnost) i offline mod.

---

### Faza 2 — `ServiceHub` implementacija i End-to-End integracija (`staging` -> `production`)
*(Backend rad se obavlja isključivo u `ServiceHub` repozitorijumu prema [`SERVICEHUB_INTEGRATION_SPEC.md`](./SERVICEHUB_INTEGRATION_SPEC.md).)*

- [ ] **2.1 Baza podataka i migracije (`TK-002`)**
  - Nadograditi postojeću SQLite `WAL` bazu (`registry.db` / `registry.staging.db`) i postojeći RBAC (`UserStore`) tabelama za `device_hardware_snapshots`, `device_dossier_entries`, `service_sessions`, `session_messages`, `tool_executions`, `pairing_requests`, `ai_slots`, `ai_slot_leases`, `audit_log`; vezati `checkpoint_saved` nalaze na `TK-002` `faults` (`source: "agy_v2"`).
- [ ] **2.2 HTTP REST + WebSocket v2 endpointi i Auth izolacija**
  - Implementirati sve endpointe iz `PROTOCOL_V2.md`, čist Python 3 stdlib RFC 6455 WebSocket (bez eksternih runtime zavisnosti) i proveru `X-Environment` (fail-closed).
  - Zaključati `session_token` za `(session_id, device_id, work_order_id, technician_id, role)` uz kanonski `dev_<12 hex>`; blokirati bilo kakav pristup drugim uređajima ili listama sesija.
- [ ] **2.3 Session Registry i paralelne sesije**
  - Omogućiti više paralelnih sesija nad istim `device_id`, uz jedinstven `ws_handle` po `session_id` i `resume_from_seq` podršku.
- [ ] **2.4 Account / Slot Orchestrator**
  - Implementirati stanja slotova (`IDLE`, `BUSY`, `COOLDOWN`, `NEEDS_REAUTH`, `DISABLED`), per-turn lease sa TTL watchdog-om, soft affinity sa re-hidracijom konteksta iz baze, automatski failover na `429`/quota i FIFO red čekanja.
- [ ] **2.5 Pluggable `AiBackend` + CLI & MCP Bridge Adapter**
  - Izolovani `HOME` folder po svakom CLI slotu (`max_concurrency = 1`), čist privremeni radni folder po potezu i session-scoped MCP bridge koji rutira `tool_call` isključivo na odgovarajući WebSocket.
  - Async job tok: dugotrajne komande (`sfc`, `dism`) i čekanje na odobrenje servisera oslobađaju AI slot odmah po slanju zahteva.
- [ ] **2.6 ServiceHub Web UI**
  - Pairing ekran (prikaz hardverskog otiska, ručno povezivanje generičkih serijskih brojeva sa radnim nalogom, izbor nastavka ili nove paralelne sesije).
  - AI Pool status dashboard (pregled stanja slotova, aktivnih lease-ova, cooldown-a i `NEEDS_REAUTH` upozorenja).
  - Dosije uređaja i Audit Trail filtriran po serviseru (`technician_id`).
- [ ] **2.7 Staging verifikacija i pilot test**
  - Izvršiti punu bezbednosnu test matricu (sekcija 4) protiv `staging` okruženja (`:8889`).
  - Testirati realan pilot na 2–3 radionička računara pre produkcije.

---

### Faza 3 — `serviser-gui`, nativizacija alata i gašenje v1
- [x] **3.1 `crates/serviser-gui` (`egui` / `eframe`)** *(kod i Windows CI build gotovi; čeka se test na Windows mašini bez GPU drajvera)*
  - Isti `serviser-core` backend kao u `serviser-cli` (bez `persistence` feature-a — Zero-Write USB).
  - Prikaz hardverskog profila uređaja (svih 8 `TK-002` komponenti), Pairing ekran, chat panel sa streaming-om, strukturisane tabele za izvršene alate i `checkpoint_saved`/`faults` zapise, modal za odobravanje `run_command`, traka za aktivnog servisera / `Switch Technician` / red čekanja i Offline mod sa eksplicitnim exportom.
  - Dodat GitHub Actions Windows release build (`serviser-cli.exe`, `serviser-gui.exe`, `config/v2.example.toml`).
  - [ ] Verifikovati rad sa software rendererom na Windows 10/11 mašini bez GPU drajvera.
- [ ] **3.2 Postepena nativizacija dijagnostičkih alata u Rust**
  - Prioritetno zameniti `device_info` i `disk_health` nativnim Rust WMI/Win32/IOCTL pozivima radi brzine i nezavisnosti od PowerShell politike.
  - Zatim postepeno migrirati `event_log_triage`, `autoruns_scan` i analizu minidump metapodataka.
- [ ] **3.3 Direktni LLM API / lokalni model adapter na ServiceHub-u**
  - Dodati `AiBackend` implementaciju za Gemini API / OpenAI-compatible (OpenRouter) / Ollama bez ikakve izmene Rust klijenta.
- [ ] **3.4 Prelazak radionice i arhiviranje v1**
  - Pripremiti produkcione Read-Only USB medijume sa `serviser-cli.exe`, `serviser-gui.exe` i `config.toml`.
  - Potvrditi da su svi serviseri obučeni za Pairing i `Switch Technician` tok.
  - Arhivirati stare v1 skripte (`Start-ServisAI.ps1`, `bin\agy.exe`, `0_Uloguj-Ovaj-Racunar.bat`, `Ukloni-Nalog-Sa-Racunara.bat`) kada v2 preuzme 100% radioničkog rada.

---

## 4. Kriterijumi prihvatanja (Definition of Done) i Bezbednosna test matrica

| ID | Test scenario | Očekivani rezultat |
| :--- | :--- | :--- |
| **SEC-01** | **Zero-Secret USB provera** | Na USB-u ne postoji nijedan token, API ključ, lozinka, `secrets.local.json`, email naloga niti podatak klijenta. |
| **SEC-02** | **Fizički Read-Only USB test** | `serviser-cli.exe` i `serviser-gui.exe` rade ceo online ciklus bez ikakve greške upisa na USB. |
| **SEC-03** | **Izolacija uređaja** | Validan `session_token` za uređaj A ne može da pročita istoriju, poruke niti sesije uređaja B (server vraća `403`/`404`). |
| **SEC-04** | **Bez curenja AI naloga** | Mrežni saobraćaj ka klijentu ne sadrži email/ime AI naloga, API ključ niti interne putanje servera. |
| **SEC-05** | **Hard-block destruktivnih komandi** | Komande tipa `format`, `diskpart clean`, `reg delete`, `bcdedit /delete` se blokiraju u `serviser-core` pre nego što se uopšte prikaže prompt za odobrenje. |
| **SEC-06** | **Fail-closed kanal provera** | Klijent na `staging` kanalu odbija da se poveže na `production` server (HTTP `409` ili pogrešan `environment`). |
| **AUD-01** | **Audit Trail po serviseru** | Svako otvaranje sesije, poruka, odobrenje/odbijanje komande, checkpoint i promena servisera (`Switch Technician`) trajno sadrže tačan `technician_id`. |
| **PAR-01** | **Paralelizacija (6 servisera / 2–3 slota)** | 6 simultanih sesija radi bez mešanja konteksta i bez cross-talk-a alata; prekobrojni potezi čekaju u FIFO redu sa tačnom pozicijom (`queue_status`). |
| **PAR-02** | **Async oslobađanje slota** | Duga komanda (`sfc`/`dism`) i čekanje na odobrenje servisera oslobađaju AI slot dok traju, pa drugi serviseri nastavljaju rad. |
| **PAR-03** | **Failover i Cooldown** | Kada jedan slot vrati `429`/quota, prelazi u `COOLDOWN`, a potez se automatski ponavlja na drugom slobodnom slotu uz re-hidraciju konteksta iz baze. |
| **PAR-04** | **Dve paralelne sesije nad istim uređajem** | Dva servisera mogu paralelno da rade na istom `device_id` bez međusobnog gaženja; obe sesije su vidljive u dosijeu uređaja. |
| **RES-01** | **Prekid mreže / BSOD i Reconnect** | Prekid WS veze tokom sesije ne gubi istoriju na serveru; `reconnect` sa `resume_from_seq` ne izvršava dvaput isti `tool_call_id`. |
| **UI-01** | **Safe Mode & bez GPU drajvera** | `serviser-cli.exe` radi čisto u Safe Mode konzoli; `serviser-gui.exe` se otvara i bez hardverske GPU akceleracije. |
| **OFF-01** | **Offline rad bez LAN mreže** | Kad ServiceHub nije dostupan, klijent nudi eksplicitni offline mod (lokalni read-only alati + export izveštaja) bez pucanja i bez lažnog AI poziva. |
