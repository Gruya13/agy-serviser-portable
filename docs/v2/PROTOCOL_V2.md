# ServiceHub v2 — Formalni HTTP REST i WebSocket Ugovor (`PROTOCOL_V2`)

**Verzija protokola:** `2.0`
**Status:** Nacrt za Fazu 1 i Fazu 2
**Kodiranje:** UTF-8 JSON (sva vremena u ISO 8601 UTC formatu, npr. `2026-12-31T12:00:00Z`)
**Povezana dokumenta:** [`ROADMAP_I_SPECIFIKACIJA.md`](./ROADMAP_I_SPECIFIKACIJA.md) | [`SERVICEHUB_INTEGRATION_SPEC.md`](./SERVICEHUB_INTEGRATION_SPEC.md)

---

## 1. Transport, LAN kanali i obavezna zaglavlja

### 1.1 LAN Auto-Discovery (zadržava v1 konvenciju)
Klijent radi isključivo u radioničkom LAN-u:
- **`production` kanal:** UDP broadcast/discovery port `8888`, podrazumevani statički fallback iz `config.toml` (trenutno `http://192.168.170.254:8080`).
- **`staging` kanal:** UDP broadcast/discovery port `8889`, podrazumevani statički fallback iz `config.toml` (trenutno `http://192.168.170.254:8081`).

### 1.2 Obavezna HTTP zaglavlja (svaki v2 REST zahtev)
```http
X-Client-System: agy-serviser-v2
X-Protocol-Version: 2.0
X-Environment: production | staging
```
Zaštićeni endpointi (posle Pairing-a) dodatno zahtevaju:
```http
Authorization: Bearer <session_token>
```

### 1.3 Fail-Closed pravila okruženja
- Ako server vrati `HTTP 409 Conflict` (neslaganje okruženja), `HTTP 401`/`403` (odbijena autentifikacija), ili polje `environment` u `/api/v2/health` ne odgovara očekivanom kanalu klijenta (posebno za `staging`), klijent **odmah prekida povezivanje** i ne sme tiho da pređe na drugi kanal.
- Na v2 USB-u ne postoji globalni `client_token` niti `secrets.local.json`. Jedini kredencijal klijenta je kratkotrajni `session_token` u RAM-u, dobijen posle Pairing odobrenja.

---

## 2. HTTP REST endpointi

### 2.1 `GET /api/v2/health`
Provera dostupnosti, verzije protokola i okruženja pre inicijalizacije Pairing-a.

**Odgovor (`200 OK`):**
```json
{
  "service": "servicehub",
  "environment": "staging",
  "protocol_version": "2.0",
  "pairing_enabled": true,
  "ai_pool_status": "available",
  "server_time": "2026-12-31T12:00:00Z"
}
```
Vrednosti za `ai_pool_status`: `"ready"` | `"available"` | `"busy"` | `"degraded"` | `"unavailable"`.

---

### 2.2 `POST /api/v2/pairing/init`
Klijent pokreće zahtev za uparivanje i šalje hardverski otisak priključenog računara.

**Zahtev:**
```json
{
  "client_version": "2.0.0",
  "client_mode": "cli",
  "hardware_fingerprint": {
    "manufacturer": "LENOVO",
    "model": "ThinkPad T14 Gen 2",
    "device_tag_hint": "LENOVO_ThinkPad_T14_Gen_2_PF3X1234",
    "serial_number": "PF3X1234",
    "is_generic_serial": false,
    "smbios_uuid": "4C4C4544-0047-3710-8058-B8C04F313233",
    "baseboard_serial": "CN08G7X123456",
    "baseboard_product": "20W0CTO1WW",
    "bios_version": "N34ET59W (1.59)",
    "cpu": "Intel Core i5-1135G7",
    "ram_gb": 16,
    "gpu": "Intel Iris Xe Graphics",
    "battery": "51Wh / Wear 8%",
    "os_version": "Windows 11 Pro 24H2",
    "disks": [
      {
        "model": "SAMSUNG MZVLQ512HBLU",
        "bus": "NVMe",
        "size_gb": 512
      }
    ],
    "mac_addresses": ["AA:BB:CC:DD:EE:FF"]
  }
}
```
*Napomene (`TK-002` usklađenost):*
- `client_mode` je `"cli"` ili `"gui"`.
- Otisak obuhvata svih 8 `TK-002` komponenti (`serial_number`, `smbios_uuid`, `baseboard_serial`, `baseboard_product`, `bios_version`, `cpu`, `ram_gb`, `gpu`, `battery`).
- Ako je serijski broj generički (npr. `To be filled by O.E.M.`, `Default string`, `None`, `000000`), klijent postavlja `is_generic_serial: true`; server **nikada** ne sme da prepiše postojeći validan SN placeholder vrednošću.
- Generički `SMBIOS UUID`-ovi (npr. `00000000-0000-0000-0000-000000000000`, `FFFFFFFF-FFFF-FFFF-FFFF-FFFFFFFFFFFF`, `03000200-0400-0500-0006-000700080009`) odbacuju se kao `null`/nevažeći.
- Fizičke `mac_addresses` prolaze kroz `shared_mac` zaštitu na serveru (deljeni radionički USB/LAN adapteri ne spajaju različite uređaje).
- **Serijski broj diska nikada ne ulazi u `hardware_fingerprint` niti u predloge povezivanja uređaja** (disk može biti zamenjen ili kloniran između mašina).

**Odgovor (`201 Created`):**
```json
{
  "poll_id": "pr_01JXYZABCDEF1234567890",
  "pairing_code": "TK-4829",
  "expires_at": "2026-12-31T12:05:00Z",
  "poll_interval_ms": 2000,
  "matched_device_hint": {
    "is_known_device": true,
    "active_sessions_count": 1
  }
}
```
*Bezbednosna napomena:* `matched_device_hint` **ne sme** sadržati ime vlasnika, istoriju intervencija niti detalje drugih sesija. Služi samo za informativnu poruku na ekranu čekanja.

---

### 2.3 `GET /api/v2/pairing/{poll_id}/status`
Klijent periodično proverava status zahteva za uparivanje.

**Odgovor — čeka se (`200 OK`):**
```json
{
  "status": "pending",
  "expires_at": "2026-12-31T12:05:00Z"
}
```

**Odgovor — odobreno (`200 OK`):**
```json
{
  "status": "approved",
  "session_token": "shs_v2_opaque_random_token_only_in_ram",
  "token_expires_at": "2026-12-31T20:00:00Z",
  "session_id": "ses_01JXYZ9999",
  "device_id": "dev_a1b2c3d4e5f6",
  "work_order_id": "WO-2026-0042",
  "device_display_name": "LENOVO ThinkPad T14 Gen 2 (PF3X1234)",
  "technician_display_name": "Marko Petrović",
  "is_resumed_session": false,
  "previous_interventions_count": 2,
  "ws_url": "ws://192.168.170.254:8081/api/v2/sessions/ses_01JXYZ9999/stream"
}
```
*Napomena:* `session_token` je jednokratno preuzet od strane klijenta; ponovno pozivanje `status` endpointa nakon preuzimanja tokena vraća `410 Gone` ili odgovor bez polja `session_token` (zaštita od presretanja).

**Odgovor — odbijeno / isteklo (`200 OK`):**
```json
{
  "status": "rejected",
  "reason": "Serviser je odbio zahtev u ServiceHub-u."
}
```
(ili `"status": "expired"`).

---

### 2.4 `POST /api/v2/sessions/{session_id}/switch-technician`
Pokreće primopredaju aktivne sesije drugom serviseru bez unosa lozinke/PIN-a na klijentskoj mašini. Zahteva `Authorization: Bearer <session_token>`.

**Zahtev:**
```json
{
  "reason": "Smena / preuzimanje dijagnostike"
}
```

**Odgovor (`201 Created`):**
```json
{
  "handoff_id": "ho_01JXYZ5555",
  "pairing_code": "TK-7314",
  "expires_at": "2026-12-31T12:15:00Z"
}
```
Klijent prikazuje kod `TK-7314`. Kada drugi serviser na svom ServiceHub nalogu odobri primopredaju, server preko aktivnog WebSocket-a šalje poruku `technician_switched` (i po potrebi rotira `session_token` ako je tako konfigurisano).

---

## 3. WebSocket sesija (`WS /api/v2/sessions/{session_id}/stream`)

### 3.1 Konekcija, redosled (`seq`) i reconnect
- Klijent otvara konekciju sa zaglavljem:
  ```http
  Authorization: Bearer <session_token>
  X-Client-System: agy-serviser-v2
  X-Protocol-Version: 2.0
  X-Environment: production | staging
  ```
- Svaka poruka **Server -> Klijent** koja menja stanje razgovora ili izvršavanja alata nosi monotono rastući `seq` (ceo broj po sesiji, počev od `1`).
- Svaka poruka ima zajednički okvir:
  ```json
  {
    "type": "<event_type>",
    "seq": 42,
    "timestamp": "2026-12-31T12:01:05Z",
    "payload": {}
  }
  ```
  (Poruke klijenta i `heartbeat` ne moraju imati `seq`, ali nose `client_msg_id` / `tool_call_id` radi idempotentnosti.)
- Pri prekidu veze (npr. kratak gubitak LAN-a), klijent se ponovo povezuje i kao prvu poruku šalje `resume` sa poslednjim primljenim `last_seq`. Server šalje propuštene događaje i ne emituje ponovo već potvrđeni `tool_call_id`.

---

### 3.2 Poruke: Klijent -> Server

#### `resume`
Šalje se odmah po reconnect-u (ili opciono na prvom otvaranju sa `last_seq: 0`).
```json
{
  "type": "resume",
  "payload": {
    "last_seq": 41,
    "in_flight_tool_call_ids": ["tc_01JXYZ_JOB_2"]
  }
}
```

#### `user_message`
Nova poruka/opis simptoma od servisera.
```json
{
  "type": "user_message",
  "payload": {
    "client_msg_id": "cm_01JXYZ0001",
    "text": "Računar se gasi na bateriji posle 5 minuta i baca Kernel-Power 41."
  }
}
```

#### `tool_progress`
Live napredak dugotrajne komande (`execution_mode: "async_job"`).
```json
{
  "type": "tool_progress",
  "payload": {
    "tool_call_id": "tc_01JXYZ_JOB_2",
    "percent": 45,
    "line": "Verification 45% complete."
  }
}
```

#### `tool_result`
Rezultat izvršenog ugrađenog alata ili odobrene komande.
```json
{
  "type": "tool_result",
  "payload": {
    "tool_call_id": "tc_01JXYZ_TOOL_1",
    "status": "completed",
    "exit_code": 0,
    "duration_ms": 1840,
    "truncated": false,
    "data": {
      "disks": [
        { "model": "SAMSUNG MZVLQ512HBLU", "health": "Warning", "wear_pct": 89, "temp_c": 54 }
      ]
    },
    "stdout": "",
    "stderr": ""
  }
}
```
Vrednosti za `status`: `"completed"` | `"failed"` | `"blocked"` | `"cancelled"` | `"timeout"`.

#### `tool_approval_response`
Eksplicitna odluka servisera o rizičnoj `run_command` komandi.
```json
{
  "type": "tool_approval_response",
  "payload": {
    "tool_call_id": "tc_01JXYZ_CMD_3",
    "approval_id": "apr_01JXYZ777",
    "decision": "approved"
  }
}
```
Vrednosti za `decision`: `"approved"` | `"rejected"`.

#### `cancel_turn`
Otkazivanje aktivnog AI poteza ili pozadinskog `async_job` zadatka (`Ctrl+C`).
```json
{
  "type": "cancel_turn",
  "payload": {
    "turn_id": "trn_01JXYZ001",
    "tool_call_id": null
  }
}
```

#### `heartbeat`
Keep-alive signal (svakih 15 sekundi).
```json
{
  "type": "heartbeat",
  "payload": {
    "client_time": "2026-12-31T12:01:30Z"
  }
}
```

---

### 3.3 Poruke: Server -> Klijent

#### `session_ready`
Šalje se po uspešnom otvaranju/obnavljanju WS sesije.
```json
{
  "type": "session_ready",
  "seq": 1,
  "timestamp": "2026-12-31T12:00:10Z",
  "payload": {
    "session_id": "ses_01JXYZ9999",
    "device_id": "dev_a1b2c3d4e5f6",
    "work_order_id": "WO-2026-0042",
    "device_display_name": "LENOVO ThinkPad T14 Gen 2 (PF3X1234)",
    "technician_display_name": "Marko Petrović",
    "replayed_events": 0,
    "active_turn_id": null
  }
}
```

#### `queue_status`
Obaveštava klijenta o čekanju na slobodan AI slot (kada je više servisera aktivno nego što ima slobodnih slotova).
```json
{
  "type": "queue_status",
  "seq": 12,
  "timestamp": "2026-12-31T12:01:06Z",
  "payload": {
    "turn_id": "trn_01JXYZ001",
    "state": "queued",
    "position": 2,
    "estimated_wait_sec": 15
  }
}
```

#### `turn_started`
AI slot je dodeljen ovom potezu (bez otkrivanja identiteta/email-a naloga).
```json
{
  "type": "turn_started",
  "seq": 13,
  "timestamp": "2026-12-31T12:01:18Z",
  "payload": {
    "turn_id": "trn_01JXYZ001"
  }
}
```

#### `slot_failover`
Neutralno obaveštenje kada je slot udario u limit/kvotu i potez je prebačen na rezervni slot.
```json
{
  "type": "slot_failover",
  "seq": 14,
  "timestamp": "2026-12-31T12:01:21Z",
  "payload": {
    "turn_id": "trn_01JXYZ001",
    "reason": "quota_cooldown",
    "message": "Potez je automatski prebačen na rezervni AI slot."
  }
}
```

#### `assistant_delta` i `assistant_done`
Strimovanje AI odgovora.
```json
{
  "type": "assistant_delta",
  "seq": 15,
  "timestamp": "2026-12-31T12:01:22Z",
  "payload": {
    "turn_id": "trn_01JXYZ001",
    "text": "Pokrećem proveru SMART stanja diska i sistemskih logova..."
  }
}
```
```json
{
  "type": "assistant_done",
  "seq": 22,
  "timestamp": "2026-12-31T12:01:29Z",
  "payload": {
    "turn_id": "trn_01JXYZ001",
    "message_id": "msg_01JXYZ004"
  }
}
```

#### `tool_call`
Zahtev servera da Rust klijent izvrši ugrađeni read-only alat (sync ili async).
```json
{
  "type": "tool_call",
  "seq": 16,
  "timestamp": "2026-12-31T12:01:23Z",
  "payload": {
    "turn_id": "trn_01JXYZ001",
    "tool_call_id": "tc_01JXYZ_TOOL_1",
    "tool_name": "disk_health",
    "execution_mode": "sync",
    "timeout_sec": 60,
    "arguments": {}
  }
}
```
Za dugotrajne alate (`system_integrity` sa `sfc`/`dism`), server šalje `"execution_mode": "async_job"` i odmah oslobađa AI slot nakon potvrde prijema; kad klijent pošalje konačni `tool_result`, server pokreće novi turn u redu čekanja.

#### `tool_approval_request`
Zahtev za eksplicitno odobrenje rizične `run_command` komande (nikada se ne izvršava automatski).
```json
{
  "type": "tool_approval_request",
  "seq": 19,
  "timestamp": "2026-12-31T12:01:25Z",
  "payload": {
    "turn_id": "trn_01JXYZ001",
    "tool_call_id": "tc_01JXYZ_CMD_3",
    "approval_id": "apr_01JXYZ777",
    "shell": "powershell",
    "command": "Get-NetAdapterAdvancedProperty -Name 'Wi-Fi'",
    "risk_level": "medium",
    "explanation": "Provera naprednih podešavanja Wi-Fi drajvera zbog pada veze.",
    "execution_mode": "sync",
    "timeout_sec": 120
  }
}
```
*Napomena:* Čak i ako serviser klikne `approved`, klijent **uvek** prvo prolazi komandu kroz svoj lokalni hard-block filter (`safety.rs`).

#### `checkpoint_saved`
Potvrda da je nalaz ili promena statusa uređaja trajno upisana na ServiceHub-u i vezana na `TK-002` `faults` evidenciju (`source: "agy_v2"`).
```json
{
  "type": "checkpoint_saved",
  "seq": 23,
  "timestamp": "2026-12-31T12:01:30Z",
  "payload": {
    "fault_id": "flt_01JXYZ0007",
    "work_order_id": "WO-2026-0042",
    "source": "agy_v2",
    "device_status": "KVAR_POTVRDJEN",
    "summary": "NVMe SSD ima 89% istrošenosti i SMART upozorenje."
  }
}
```

#### `technician_switched`
Obaveštenje o uspešnoj primopredaji sesije drugom serviseru.
```json
{
  "type": "technician_switched",
  "seq": 24,
  "timestamp": "2026-12-31T12:10:00Z",
  "payload": {
    "previous_technician": "Marko Petrović",
    "technician_display_name": "Jelena Jovanović",
    "rotated_session_token": null
  }
}
```

#### `error`
Standardizovana greška.
```json
{
  "type": "error",
  "seq": 25,
  "timestamp": "2026-12-31T12:10:05Z",
  "payload": {
    "code": "NO_AI_SLOTS_AVAILABLE",
    "message": "Svi AI slotovi su trenutno nedostupni ili u cooldown stanju.",
    "retryable": true
  }
}
```
Standardni kodovi grešaka:
- `ENV_MISMATCH` (`409`) — neslaganje `production`/`staging` kanala.
- `TOKEN_INVALID_OR_EXPIRED` (`401`) — nevažeći ili istekao `session_token`.
- `DEVICE_SCOPE_VIOLATION` (`403`) — pokušaj pristupa tuđem uređaju/sesiji.
- `NO_AI_SLOTS_AVAILABLE` — nema dostupnih AI slotova u pool-u.
- `TURN_TIMEOUT` — istekao timeout za AI potez.
- `TOOL_BLOCKED_BY_POLICY` — komanda odbijena lokalnim ili serverskim bezbednosnim filterom.

---

## 4. Katalog alata i bezbednosnih nivoa

| Naziv alata (`tool_name`) | Izvršavanje | Dozvola | Opis |
| :--- | :--- | :--- | :--- |
| `device_info` | `sync` | Automatski (read-only) | Proizvođač, model, serial, UUID, BIOS, CPU, RAM, diskovi |
| `disk_health` | `sync` | Automatski (read-only) | SMART / NVMe telemetrija, wear, temperatura, greške |
| `event_log_triage` | `sync` | Automatski (read-only) | Kritične greške (System/Application), Kernel-Power 41, WHEA |
| `minidump_report` | `sync` | Automatski (read-only) | Analiza postojećih minidump fajlova i BugCheck kodova |
| `autoruns_scan` | `sync` | Automatski (read-only) | Pregled sumnjivih Run ključeva, Scheduled Tasks i temp procesa |
| `system_integrity` | `async_job` | Automatski (read-only) | Provera integriteta komponenti (`sfc /verifyonly`, `dism /checkhealth` / scan) |
| `run_command` | `sync` ili `async_job` | **Obavezno odobrenje + hard-block filter** | Proizvoljna dijagnostička PowerShell/CMD komanda |

### Minimalna hard-block lista u `serviser-core` (nikada se ne izvršava ni uz odobrenje)
- Brisanje ili formatiranje diskova/particija: `format `, `diskpart` (sa `clean`, `delete`, `format`), `Clear-Disk`, `Remove-Partition`, `cipher /w`
- Destruktivna izmena boot/system konfiguracije: `bcdedit /delete`, `bcdedit /deletevalue`
- Brisanje sistemskih ili korisničkih fajlova: `reg delete`, `rd /s`, `rmdir /s`, `del /f /s` i `Remove-Item -Recurse` nad kritičnim putanjama (`C:\Windows`, `C:\Users`, `HKLM:\SYSTEM`)
- Prekid/isključivanje zaštite bez eksplicitnog alata: `Set-MpPreference -DisableRealtimeMonitoring $true`

---

## 5. Bezbednosne garancije protokola

1. Klijent **nema nijedan endpoint** za listanje drugih uređaja, pretragu po proizvoljnom serijskom broju niti čitanje sesija van svog `session_id`.
2. Kanonski `device_id` prati isključivo `TK-002` format `dev_<12 hex>` (`^dev_[0-9a-f]{12}$`). `session_token` je neproziran (opaque) token zaključan na serveru za tačno jedan `(session_id, device_id, work_order_id, technician_id, role)`.
3. Server **nikada** ne šalje klijentu: API ključeve, OAuth tokene, email/ime AI naloga, lozinke/hash-eve servisera ni interne putanje na serveru.
4. Sva istorija drugih intervencija istog uređaja ostaje na serveru; AI je čita u pozadini prilikom kreiranja konteksta sesije.
5. U `hardware_fingerprint` i predlozima povezivanja važe `TK-002` radioničke zaštite: `shared_mac`, odbacivanje generičkih `SMBIOS UUID`-ova, zabrana prepisivanja validnog SN placeholderom i zabrana korišćenja SN diska.
