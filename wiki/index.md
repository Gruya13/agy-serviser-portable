---
title: "Početni Indeks Znanja (Map of Content)"
type: index
created: 2026-10-09
updated: 2026-12-31
tags:
  - moc
  - index
  - wiki
---

# Početni Indeks Znanja: AGY Serviser Portable

Dobrodošli u centralnu bazu znanja i dugoročnu Obsidian memoriju projekta **AGY Serviser Portable** (Antigravity CLI Portable).

---

## 🗺️ Mape Sadržaja (Navigacija)

### 1. 🏛️ Arhitektura Sistema (`architecture/`)
- [[architecture/overview]] — Šestoslojni model, tokovi podataka, integracija i bezbednost.

### 2. 📋 Arhitektonske Odluke (`decisions/`)
- [[decisions/ADR-0001-portable-usb-architecture]] — Arhitektura prenosivog USB CLI agenta i headless autorizacija.
- [[decisions/ADR-0002-hardware-write-protect-and-device-fingerprint]] — Hardverska identifikacija, Write-Protect i separacija po uređajima.
- [[decisions/ADR-0003-servis-hub-bidirectional-sync]] — Dvosmerna integracija sa Servis Hub-om, UDP discovery i offline red.
- [[decisions/ADR-0004-preflight-registration-and-live-checkpoint]] — Pre-flight auto-registracija, kontekstni izvodi i in-flight checkpoint sinhronizacija.
- [[decisions/ADR-0005-rust-harness-server-ai-proxy-and-zero-secret-usb]] — AGY Serviser v2: Rust harness, ServiceHub AI Proxy, Zero-Secret USB, pairing, audit po serviseru i orkestracija naloga.

### 3. 📖 Domen i Rečnik (`domain/`)
- [[domain/glossary]] — Rečnik stručnih pojmova, skraćenica i definicija u servisu.

### 4. 🧠 Memorija i Zamke (`memory/`)
- [[memory/gotchas]] — Evidencija uočenih problema, bagova (conhost, chcp, generički serijski brojevi) i rešenja.

### 5. 📑 Šabloni (`templates/`)
- [[templates/template-adr]] — Šablon za novu arhitektonsku odluku.
- [[templates/template-concept]] — Šablon za opis novog koncepta.
- [[templates/template-gotcha]] — Šablon za veći izolovani problem.
- [[templates/template-task]] — Šablon za izveštaj o završenom zadatku.

---

## 📂 Spoljna Projektna Dokumentacija
- [`TEHNICKA_DOKUMENTACIJA.md`](../TEHNICKA_DOKUMENTACIJA.md) — Glavni, sveobuhvatni tehnički referentni priručnik sistema.
- [`UPUTSTVO_ZA_KORISCENJE.md`](../UPUTSTVO_ZA_KORISCENJE.md) — Servisni priručnik za rad tehničara na terenu.
- [`README.md`](../README.md) — Brzi vodič i sažetak projekta.
- [`istorija_izrade.md`](../istorija_izrade.md) — Hronološki dnevnik izmena i implementacija.
- [`docs/v2/ROADMAP_I_SPECIFIKACIJA.md`](../docs/v2/ROADMAP_I_SPECIFIKACIJA.md) — Plan rada po fazama, struktura Rust workspace-a i test matrica za v2.
- [`docs/v2/PROTOCOL_V2.md`](../docs/v2/PROTOCOL_V2.md) — Formalni HTTP REST + WebSocket v2 ugovor između Rust klijenta i ServiceHub-a.
- [`docs/v2/SERVICEHUB_INTEGRATION_SPEC.md`](../docs/v2/SERVICEHUB_INTEGRATION_SPEC.md) — Specifikacija baze, Pairing UI, AI Pool Orchestrator-a i MCP Bridge adaptera za ServiceHub.
