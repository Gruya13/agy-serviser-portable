# ServiceHub v2 — Integraciona specifikacija (Serverska strana)

**Status:** Spremno za implementaciju u `ServiceHub` repozitorijumu (Faza 2)
**Datum:** 31.12.2026.
**Povezani ugovor:** [`PROTOCOL_V2.md`](./PROTOCOL_V2.md)
**Arhitektonska odluka:** [`ADR-0005`](../../wiki/decisions/ADR-0005-rust-harness-server-ai-proxy-and-zero-secret-usb.md)

> [!NOTE]
> Ovaj dokument definiše zahteve za **ServiceHub** repozitorijum. `AGY Serviser` i `ServiceHub` ostaju strogo odvojeni repozitorijumi i komuniciraju isključivo preko HTTP REST + WebSocket v2 ugovora.

---

## 1. Pregled serverske arhitekture

```mermaid
flowchart LR
    subgraph Clients["Klijentski računari (Read-Only Zero-Secret USB)"]
        C1["USB v2 — Serviser 1 (CLI/GUI)"]
        C2["USB v2 — Serviser 2 (CLI/GUI)"]
        C3["USB v2 — Serviser N (CLI/GUI)"]
    end

    subgraph Hub["ServiceHub Server (LAN)"]
        REST["HTTP REST API v2 (Health / Pairing / Handoff)"]
        WS["Session Registry & Python stdlib RFC 6455 WS"]
        UI["ServiceHub Web UI (Pairing / AI Pool / Dosije / Audit)"]
        ORCH["Account / Slot Orchestrator (Per-turn Lease + FIFO Queue)"]
        DB[("SQLite WAL (registry.db / registry.staging.db)")]

        subgraph Adapters["Pluggable AiBackend Adapter sloj"]
            A1["Adapter 1: CLI + MCP Bridge (Izolovani HOME po slotu)"]
            A2["Adapter 2: Direktni API (Gemini / OpenRouter / Ollama)"]
        end
    end

    C1 -->|"REST + WS"| REST
    C2 -->|"REST + WS"| WS
    C3 -->|"REST + WS"| WS
    REST --> DB
    WS --> DB
    UI --> REST
    UI --> DB
    WS <--> ORCH
    ORCH --> DB
    ORCH --> A1
    ORCH --> A2
    A1 -.->|"session-scoped MCP tool_call"| WS
    A2 -.->|"tool_call"| WS
```

---

## 2. Konceptualni model baze podataka

ServiceHub koristi postojeću **SQLite bazu u `WAL` modu** (`registry.db` za `production`, `registry.staging.db` za `staging`, sa uključenim `busy_timeout`), postojeći **RBAC (`UserStore`)** i čist **Python 3 stdlib RFC 6455 WebSocket** — bez eksternih runtime zavisnosti.

| Tabela | Ključna polja | Namena |
| :--- | :--- | :--- |
| `users` (`UserStore` RBAC) | `id`, `username`, `display_name`, `role`, `is_active`, `created_at` | Postojeći nalozi servisera i RBAC (autentifikacija isključivo na ServiceHub-u) |
| `devices` (`TK-002`) | `id` (`dev_<12 hex>`), `device_tag`, `serial_number`, `is_generic_serial`, `smbios_uuid`, `baseboard_serial`, `baseboard_product`, `bios_version`, `manufacturer`, `model`, `status`, `created_at`, `updated_at` | Kanonski digitalni dosije uređaja (`^dev_[0-9a-f]{12}$`; zabrana prepisivanja validnog SN placeholderom) |
| `work_orders` (`TK-002`) | `id` (`WO-...`), `device_id`, `status`, `created_at` | Radni nalozi vezani za kanonski `device_id` |
| `faults` (`TK-002`) | `id`, `device_id`, `work_order_id`, `session_id`, `source` (`"agy_v2"`), `severity`, `summary`, `created_at` | Dijagnostički nalazi i `checkpoint_saved` zapisi sa `source: "agy_v2"` |
| `device_hardware_snapshots` | `id`, `device_id`, `cpu`, `ram_gb`, `gpu`, `battery`, `os_version`, `disks_json` (bez SN diska), `mac_addresses_json` (`shared_mac` filtrirano), `captured_at` | Istorija hardverskog stanja svih 8 `TK-002` komponenti |
| `device_dossier_entries` | `id`, `device_id`, `work_order_id`, `session_id`, `technician_id`, `entry_type` (`summary`, `checkpoint`, `part_replaced`, `status_change`), `summary`, `status_after`, `created_at` | Sažeta istorija intervencija koju nova sesija nasleđuje |
| `pairing_requests` | `id` (`poll_id`), `pairing_code`, `status` (`pending`/`approved`/`rejected`/`expired`/`consumed`), `hardware_fingerprint_json`, `approved_device_id` (`dev_<12 hex>`), `approved_work_order_id` (`WO-...`), `approved_technician_id`, `target_session_id`, `expires_at`, `created_at` | Device-Code zahtevi za uparivanje i `Switch Technician` handoff |
| `service_sessions` | `id`, `device_id` (`dev_<12 hex>`), `work_order_id` (`WO-...`), `current_technician_id`, `session_token_hash`, `token_expires_at`, `client_mode`, `status` (`active`/`closed`/`archived`), `preferred_slot_id`, `last_seq`, `created_at`, `closed_at` | Odvojene sesije (dozvoljeno više paralelnih sesija po `device_id`) |
| `session_messages` | `id`, `session_id`, `seq`, `role` (`user`/`assistant`/`system`), `technician_id`, `turn_id`, `content`, `created_at` | Kompletan razgovor (izvor za re-hidraciju konteksta na bilo kom slotu) |
| `tool_executions` | `id`, `tool_call_id` (UNIQUE), `session_id`, `turn_id`, `technician_id`, `tool_name`, `execution_mode`, `command`, `approval_status`, `approved_by_technician_id`, `status`, `exit_code`, `result_json`, `stdout`, `stderr`, `duration_ms`, `created_at`, `finished_at` | Evidencija svih alata, odobrenja i rezultata (idempotentnost po `tool_call_id`) |
| `ai_slots` | `id`, `label`, `adapter_type` (`cli_mcp`/`gemini_api`/`openai_compat`/`ollama`), `profile_path_or_ref`, `priority`, `max_concurrency`, `status` (`IDLE`/`BUSY`/`COOLDOWN`/`NEEDS_REAUTH`/`DISABLED`), `cooldown_until`, `last_used_at`, `last_error` | Pool AI naloga / API ključeva / lokalnih modela |
| `ai_slot_leases` | `id`, `slot_id`, `session_id`, `turn_id`, `acquired_at`, `expires_at`, `released_at`, `release_reason` | Evidencija i watchdog za zaključavanje slotova po potezu |
| `audit_log` | `id`, `timestamp`, `device_id`, `work_order_id`, `session_id`, `technician_id`, `action`, `details_json` | Nepromenljivi zapis ko je šta uradio |

### `TK-002` radioničke zaštite identiteta uređaja
- Kanonski `device_id` je isključivo format `dev_<12 hex>`.
- `shared_mac`: deljeni radionički mrežni adapteri ne spajaju različite uređaje.
- Odbacivanje generičkih `SMBIOS UUID`-ova (`00000000-...`, `FFFFFFFF-...`, `03000200-0400-0500-0006-000700080009`).
- Zabrana prepisivanja postojećeg validnog serijskog broja placeholder vrednošću.
- **SN diska nikada ne ulazi u hardverski otisak niti u predloge povezivanja.**

> [!IMPORTANT]
> `session_token` se u bazi čuva **isključivo kao kriptografski hash** (`session_token_hash`), nikada u čistom tekstu.

---

## 3. Paralelizacija i izolacija sesija

1. **Session Registry (u memoriji):**
   - Mapa `session_id -> ActiveSessionHandle { ws_sender, device_id, current_technician_id, last_seq }`.
   - Za jedan `session_id` postoji najviše jedna aktivna WS konekcija (novi reconnect zamenjuje staru za isti `session_id`).
   - **Dozvoljeno je više paralelnih sesija nad istim `device_id`:** dva servisera mogu nezavisno da otvore dve sesije za isti računar i obe se uredno čuvaju u zajedničkom dosijeu uređaja.
2. **Garancija bez cross-talk-a:**
   - Svaki AI potez dobija **session-scoped MCP bridge / kontekst** sa fiksiranim `session_id` i `device_id`.
   - Poziv alata iz AI slota tehnički može da se prosledi isključivo na WebSocket konekciju tog `session_id`.
3. **Izolacija konteksta:**
   - Nova sesija dobija: (a) hardverski profil trenutnog `device_id`, (b) sažetak prethodnih `device_dossier_entries` **samo tog uređaja**, bez starih sirovih logova i bez ikakvog pristupa drugim uređajima.

---

## 4. Account / Slot Orchestrator

```mermaid
stateDiagram-v2
    [*] --> IDLE
    IDLE --> BUSY: "dodela per-turn lease"
    BUSY --> IDLE: "turn završen ili async_job poslat"
    BUSY --> COOLDOWN: "429 / quota limit"
    BUSY --> NEEDS_REAUTH: "auth / login greška"
    COOLDOWN --> IDLE: "cooldown_until istekao"
    NEEDS_REAUTH --> IDLE: "admin ponovo ulogovao slot"
    IDLE --> DISABLED: "ručno isključeno"
    DISABLED --> IDLE: "ručno uključeno"
```

### Pravila dodele i oslobađanja slotova
1. **Per-turn lease:** AI slot je zauzet isključivo dok generiše odgovor i izvršava brze `sync` alate (tipično 5–20 s). Oslobađa se čim AI završi potez.
2. **Soft affinity + re-hidracija:** Kada sesija traži novi potez, orkestrator prvo pokušava da dobije `preferred_slot_id` te sesije (ako je `IDLE` i ima slobodan kapacitet ispod `max_concurrency`). U suprotnom bira sledeći slobodan slot po prioritetu i **re-hidrira kontekst sesije iz baze** (`device_dossier_entries` + relevantne poruke iz `session_messages`).
3. **FIFO Fair Queue:** Ako su svi slotovi zauzeti, potez ulazi u FIFO red čekanja i klijentu se šalje `queue_status` sa ažuriranom pozicijom.
4. **Automatski Failover i Cooldown:** Ako slot tokom poteza vrati `429` / quota grešku, odmah prelazi u `COOLDOWN` (sa `cooldown_until`), lease se zatvara, potez se automatski ponavlja na sledećem slobodnom slotu, a klijent dobija neutralnu poruku `slot_failover`.
5. **Auth watchdog:** Na grešku autentifikacije slot prelazi u `NEEDS_REAUTH` i prikazuje jasno upozorenje u ServiceHub admin panelu.
6. **Lease TTL Watchdog:** Pozadinski zadatak oslobađa zaglavljene lease-ove kojima je istekao `expires_at` kako slot nikada ne bi ostao trajno blokiran.
7. **Async obrazac za spore komande i čekanje na odobrenje:**
   - Kada AI zatraži `async_job` (npr. `sfc`, `dism`) ili pošalje `tool_approval_request`, server odmah prosleđuje zahtev klijentu, **zatvara trenutni turn i oslobađa AI slot**.
   - Kada stigne konačni `tool_result` (ili `tool_approval_response: rejected`), server automatski stavlja novi turn u FIFO red za nastavak analize.

---

## 5. Pluggable AI Adapter sloj (`AiBackend`)

Apstraktni interfejs na serveru izoluje protokol klijenta od načina pozivanja AI modela:

- **`execute_turn(slot, session_context, tool_bridge) -> TurnStream`**
  - Strimuje `assistant_delta`, prosleđuje `tool_call` / `tool_approval_request`, vraća `TurnOutcome` (`Done`, `QuotaExceeded`, `AuthError`, `TransientError`, `Cancelled`).

### Adapter 1 (prelazni — Faza 2): Izolovani CLI + MCP Bridge
- Svaki CLI nalog (npr. postojeća Google AI Pro pretplata) ima **sopstveni izolovani `HOME`/profil direktorijum na serveru** (`ai-slots/slot-01`, `slot-02`, ...), sa `max_concurrency = 1`.
- Za svaki potez pravi se čist privremeni radni folder po sesiji koji se briše posle poteza (slot ne pamti prethodnog klijenta).
- Zvanični CLI dobija session-scoped MCP server koji izlaže alate iz `PROTOCOL_V2.md` i rutira pozive ka odgovarajućem klijentskom WebSocket-u.

### Adapter 2 (dugoročni — Faza 3+): Direktni API / lokalni modeli
- Implementacije za Gemini API, OpenAI-compatible (OpenRouter) i lokalni Ollama/vLLM server.
- Podržava `max_concurrency > 1` po ključu, nativni streaming i tool calling, bez ikakvih promena na Rust klijentu ili WebSocket protokolu.

---

## 6. Zahtevi za ServiceHub Web UI

1. **Pairing & Handoff ekran (za ulogovane servisere):**
   - Pregled aktivnih zahteva sa kodom (npr. `TK-4829`), imenom modela, hardverskim otiskom i oznakom `is_generic_serial`.
   - Ako je serijski broj generički, serviser može jednim klikom ručno da poveže sesiju sa postojećim radnim nalogom / uređajem.
   - Ako uređaj ima prethodnu ili trenutno aktivnu sesiju, serviser bira: **Nastavi postojeću sesiju** ili **Otvori novu paralelnu sesiju**.
   - Jednim klikom odobrava ili odbija `Switch Technician` handoff kodove.
2. **AI Pool status dashboard (admin):**
   - Prikaz svih slotova (`IDLE`, `BUSY`, `COOLDOWN` sa odbrojavanjem, `NEEDS_REAUTH`, `DISABLED`), trenutne dužine FIFO reda, aktivnih sesija i dugmadi za privremeno isključivanje / reset cooldown-a.
3. **Dosije uređaja:**
   - Hronološki prikaz hardverskih snapshot-a, sažetaka intervencija, svih paralelnih/zatvorenih sesija i izvršenih alata.
4. **Audit Trail pregled:**
   - Filtriranje po `technician_id`, `device_id`, `session_id` i tipu akcije (posebno pregled svih odobrenih i odbijenih `run_command` komandi).
