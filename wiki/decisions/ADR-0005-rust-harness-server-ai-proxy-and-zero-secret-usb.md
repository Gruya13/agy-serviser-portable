---
title: "ADR-0005: AGY Serviser v2 — Rust Harness, ServiceHub AI Proxy, Zero-Secret USB i Orkestracija Naloga"
type: decision
status: proposed
created: 2026-12-31
updated: 2026-12-31
tags:
  - adr
  - decision
  - architecture
  - v2
  - rust
  - zero-secret-usb
  - pairing
  - ai-gateway
  - account-orchestrator
  - audit-trail
  - servis-hub
---

# ADR-0005: AGY Serviser v2 — Rust Harness, ServiceHub AI Proxy, Zero-Secret USB i Orkestracija Naloga

## 1. Kontekst i problem

Trenutna v1 arhitektura (`Start-ServisAI.ps1` + `bin\agy.exe` + PowerShell skripte) dokazala je vrednost u radionici, ali ima nekoliko strukturnih slabosti koje ograničavaju bezbednost, skaliranje i dugoročno održavanje:

1. **Kredencijali i OAuth tokeni na USB medijumu:** `Start-ServisAI.ps1` čuva Google OAuth tokene u `data\accounts\primary` i `data\accounts\fallback` direktno na USB-u, a zatim preko mehanizma *Smart Token Bridge* privremeno kopira tokene u `%USERPROFILE%\.gemini\antigravity-cli\` na klijentskoj mašini. U slučaju krađe/zaraze USB-a ili naglog pada sistema (BSOD), postoji rizik da akreditivi procure ili ostanu na klijentskom računaru.
2. **Klijentski podaci drugih mašina na USB-u:** Lokalni folder `devices\<DeviceTag>` gomila kartone i izveštaje više klijenata na istom fizičkom medijumu, što predstavlja rizik po privatnost i omogućava kompromitovanom računaru uvid u tuđe dijagnostike.
3. **Zavisnost od `bin\agy.exe` (~190 MB):** Nema fine kontrole nad bezbednosnim granicama alata, interfejsom, konkurentnošću niti integracijom sa centralnim serverom; svaka promena eksternog CLI-ja može poremetiti radni tok.
4. **Ručna orkestracija više naloga:** Prebacivanje na rezervni nalog (`-Fallback`) radi se ručno, bez automatskog praćenja kvota, zauzetosti ili paralelnog opsluživanja više servisera.
5. **Nedostatak jasne odgovornosti (Audit Trail po serviseru):** Sistem ne vezuje svaku dijagnostičku radnju, odobrenje komande i izveštaj za konkretnog prijavljenog servisera.

## 2. Razmatrane opcije

- **Opcija A — Zadržavanje v1 (`agy.exe` + PowerShell) uz kozmetičke izmene:** Najmanji inicijalni trud, ali ostavlja OAuth tokene na USB-u, ~190 MB eksternu zavisnost i nema pravu izolaciju konteksta ni orkestraciju naloga.
- **Opcija B — Fat Rust klijent sa direktnim AI API pozivima i privremenim tokenom:** Eliminisalo bi `agy.exe`, ali bi API ključevi/tokeni i istorija razgovora i dalje povremeno stizali do klijentskog PC-ja, uz složenije upravljanje kvotama i više naloga.
- **Opcija C — Thin Rust Harness + ServiceHub AI Proxy + Zero-Secret Read-Only USB + Account Orchestrator:** Klijent na USB-u ne poseduje nikakve tajne ni istoriju drugih uređaja; ServiceHub vodi sesije, kontekst u bazi, pairing, audit po serviseru i orkestraciju AI slotova iza jedinstvenog HTTP/WebSocket ugovora.

## 3. Odluka

Izabrana je **Opcija C — AGY Serviser v2 arhitektura**, zasnovana na sledećih 8 usaglašenih odluka:

1. **100% Read-Only i Zero-Secret USB:**
   - USB medijum u online radu sadrži isključivo binarne fajlove (`serviser-cli.exe`, `serviser-gui.exe`) i javni `config.toml` (kanali/portovi, nula tajni).
   - Svi izveštaji, logovi i sesije čuvaju se isključivo na ServiceHub-u, pa USB može biti fizički write-protected radi maksimalne zaštite od malvera.
   - Lokalni export izveštaja koristi se samo eksplicitno u offline modu kada klijentski računar nema LAN mrežu.

2. **ServiceHub kao AI Proxy (Gateway) i Server-Owned Context (`TK-002` usklađen):**
   - Nijedan AI ključ ili nalog nikada ne napušta ServiceHub server.
   - ServiceHub koristi postojeću SQLite `WAL` bazu (`registry.db` / `registry.staging.db`), postojeći RBAC (`UserStore`) i čist **Python 3 stdlib RFC 6455 WebSocket** (bez eksternih runtime zavisnosti).
   - Kontekst razgovora, hardverski profil (svih 8 `TK-002` komponenti, bez SN diska u otisku) i istorija intervencija žive isključivo u ServiceHub bazi vezani za kanonski `device_id` (`dev_<12 hex>`) i radni nalog (`work_order_id`: `WO-...`).
   - Dijagnostički checkpointi (`checkpoint_saved`) vezuju se na `TK-002` `faults` tabelu (`source: "agy_v2"`).
   - Dosije uređaja i odvojene sesije su razdvojeni: dozvoljeno je više paralelnih sesija nad istim uređajem, a nova sesija automatski dobija sažetak prethodnih intervencija bez punjenja konteksta starim sirovim logovima.

3. **Zero-Secret Pairing (Device-Code flow) i identitet servisera:**
   - Na klijentskoj mašini nikada se ne unosi lozinka niti PIN servisera (zaštita od keyloggera).
   - Rust klijent očitava hardverski otisak, šalje ga na ServiceHub i prikazuje kratak kod (npr. `TK-4829`).
   - Prijavljeni serviser odobrava kod u ServiceHub web/mobilnoj aplikaciji (po potrebi povezuje uređaj sa radnim nalogom za generičke serijske brojeve) i bira nastavak postojeće ili otvaranje nove paralelne sesije.
   - Server izdaje kratkotrajni `session_token` (čuva se **samo u RAM-u** klijenta) zaključan za `(session_id, device_id, technician_id, role)`.
   - Podržan je `Switch Technician` handoff za primopredaju sesije tokom rada, a kompletan Audit Trail beleži `technician_id` za svaku poruku, odobrenje/odbijanje komande, checkpoint i izveštaj.

4. **Pluggable AI Adapter i Account/Slot Orchestrator:**
   - ServiceHub uvodi apstrakciju `AiBackend` adaptera tako da Rust klijent nikada ne zna koji je AI provajder u pozadini.
   - Za prelazni period koristi se izolovani **CLI + MCP Bridge adapter** na serveru (zvanični `agy`/`gemini` CLI ulogovan isključivo na serveru po izolovanom `HOME` folderu slota), što omogućava korišćenje postojećih Google AI Pro pretplata bez čuvanja tokena na USB-u.
   - Dugoročno se bez ikakvih izmena na Rust klijentu uključuje **direktni API adapter** (Gemini API, OpenAI-compatible/OpenRouter, lokalni Ollama/vLLM).
   - **Paralelizacija više servisera:** Orkestrator upravlja pool-om AI slotova (`IDLE`, `BUSY`, `COOLDOWN`, `NEEDS_REAUTH`, `DISABLED`) uz **per-turn lease**, **soft affinity** (preferira poslednji slot sesije, uz re-hidraciju konteksta iz baze pri promeni slota), **automatski failover/cooldown** na `429`/quota greške, **FIFO fair queue** i **async job obrazac** za dugotrajne komande (`sfc`, `dism`) koje oslobađaju AI slot dok traju.

5. **Rust Cargo Workspace (odvojeni CLI i GUI):**
   - `crates/serviser-core` — zajedničko jezgro (discovery, hardverski fingerprint, pairing, WebSocket sesija, hibridni izvršilac alata).
   - `crates/serviser-cli` — lagani terminal TUI (`ratatui`), pouzdan u Safe Mode-u i bez GPU drajvera.
   - `crates/serviser-gui` — zaseban desktop interfejs (`egui`/`eframe`), jedan `.exe` bez WebView2 zavisnosti, radi i sa software rendererom.
   - `crates/serviser-mock-hub` — lokalni testni server za E2E razvoj u Fazi 1.

6. **Hibridni bezbednosni model alata:**
   - Ugrađeni tipizirani read-only dijagnostički alati (`device_info`, `disk_health`, `event_log_triage`, `minidump_report`, `system_integrity`, `autoruns_scan`) izvršavaju se automatski — u Fazi 1 preko ugrađenih postojećih PowerShell skripti (`include_str!`), a postepeno nativnim Rust Win32/WMI/IOCTL pozivima.
   - Generički `run_command` (PowerShell/CMD) prolazi kroz hard-coded blocklist destruktivnih komandi i **uvek** zahteva eksplicitno odobrenje servisera sa punom evidencijom u audit logu.

7. **Isključivo radionički LAN i `production`/`staging` kanali:**
   - Zadržava se LAN-only rad uz UDP auto-discovery (`:8888` za `production`, `:8889` za `staging`) i statički LAN URL sa fail-closed proverom okruženja.

8. **Transportni protokol (HTTP REST + WebSocket):**
   - HTTP REST za health, discovery, pairing i handoff; jedna dvosmerna WebSocket konekcija (`WS /api/v2/sessions/{session_id}/stream`) za streaming AI odgovora, `tool_call` zahteve, live progres dugih komandi, `queue_status`, `slot_failover` i trenutno otkazivanje.

## 4. Posledice

### Pozitivne
- **Maksimalna bezbednost i privatnost:** Nula AI kredencijala, nula lozinki servisera i nula tuđih servisnih kartona na USB-u ili klijentskom PC-ju.
- **Otpornost na malver i BSOD:** Read-Only USB je imun na zarazu; prekidi i BSOD ne gube podatke jer je kontekst perzistentan na ServiceHub-u.
- **Skalabilan timski rad:** 2–3 AI slota bez problema opslužuju 6–10 servisera istovremeno zahvaljujući per-turn lease-u, FIFO redu i async izvršavanju sporih komandi.
- **Potpuna sledljivost (Audit Trail):** Tačno se zna koji je serviser otvorio sesiju, poslao poruku, odobrio rizičnu komandu i zaključio izveštaj.
- **Modularnost i dugoročna nezavisnost:** Mali Rust binarni fajlovi (~5–15 MB) i čista granica između klijenta i AI provajdera na serveru.

### Negativne / Rizici i ublažavanje
- **Ograničenja CLI + MCP Bridge adaptera:** Zvanični CLI alati imaju sopstveni tempo i limite sesija (npr. Google AI Pro pretplata nema zvaničan API za custom harness). *Ublažavanje:* `AiBackend` adapter interfejs je strogo odvojen od WS protokola i baze, tako da je prelazak na direktni API / lokalni model moguć bez diranja Rust klijenta.
- **Prekidi mreže tokom dugih komandi ili BSOD:** *Ublažavanje:* WebSocket protokol podržava `reconnect` sa `resume_from_seq` i idempotentan `tool_call_id` da se isti alat ne bi izvršavao dvaput.
- **Generički serijski brojevi matičnih ploča (`To be filled by O.E.M.`):** *Ublažavanje:* Pairing šalje prošireni `TK-002` hardverski otisak (svih 8 komponenti: `serial_number`, `smbios_uuid`, `baseboard_serial`, `baseboard_product`, `bios_version`, `cpu`, `ram_gb`, `gpu`, `battery`) plus fizičke `mac_addresses` (uz `shared_mac` zaštitu, odbacivanje generičkih UUID-ova, zabranu prepisivanja validnog SN placeholderom i **bez SN diska u otisku**), i omogućava serviseru ručno vezivanje za postojeći radni nalog (`WO-...`) pri odobravanju.
- **Veći inicijalni napor za v2:** *Ublažavanje:* Paralelni razvoj po fazama — postojeći v1 (`Start-ServisAI.ps1` + `agy.exe`) ostaje netaknut i operativan do završetka Faze 3.

## 5. Povezane beleške i dokumentacija
- Početni indeks: [[index]]
- Prethodne odluke: [[decisions/ADR-0001-portable-usb-architecture]], [[decisions/ADR-0002-hardware-write-protect-and-device-fingerprint]], [[decisions/ADR-0003-servis-hub-bidirectional-sync]], [[decisions/ADR-0004-preflight-registration-and-live-checkpoint]]
- Detaljna dokumentacija za realizaciju:
  - [`docs/v2/ROADMAP_I_SPECIFIKACIJA.md`](../../docs/v2/ROADMAP_I_SPECIFIKACIJA.md)
  - [`docs/v2/PROTOCOL_V2.md`](../../docs/v2/PROTOCOL_V2.md)
  - [`docs/v2/SERVICEHUB_INTEGRATION_SPEC.md`](../../docs/v2/SERVICEHUB_INTEGRATION_SPEC.md)
