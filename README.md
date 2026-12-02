# Aidmed One / Aidlab Monitor (TempLab)

Aplikacja desktopowa (**Tauri v2 + Rust + React/TypeScript**) do bezpośredniego odbioru i analizy sygnałów biomedycznych z czujnika **Aidmed One / Aidlab** przez Bluetooth Low Energy (BLE) — **bez potrzeby uruchamiania mostka Pythona**.

Wszystkie binarne biblioteki natywne oficjalnego **Aidlab SDK** (licencja MIT) są już włączone w repozytorium (`app/src-tauri/vendor/aidlab/`) dla **macOS, Windows (x64), Linux (x86_64 / aarch64), iOS oraz Androida**.

## Funkcje aplikacji

* **Live Monitor (`#/`)** — kalibrowany monitor EKG `250 Hz` (`25 mm/s`, `10 mm/mV`, filtr RBJ `0.5–40 Hz` + notch `50/60 Hz`, tryb ICU Sweep i Scroll), tętno, temperatura skóry, oddech, kroki, bateria, stan przylegania elektrod oraz **Demo Mode** (syntetyczne EKG bez sprzętu).
* **Analiza HRV (Task Force 1996 / Kubios)** — filtracja artefaktów/ektopii i przerw BLE, dziedzina czasu (`RMSSD`, `ln(RMSSD)`, `SDNN`, `pNN50`/`pNN20`), wykres **Poincaré (`SD1`, `SD2`, `SD2/SD1`)**, indeks stresu **Baevsky SI** oraz widmo mocy **Lomb-Scargle PSD** (`VLF`, `LF`, `HF`, `LF/HF`, `HF peak`) w oknach `60 s / 2 min / 5 min`.
* **Raw Data Recorder (`#/record`)** — natywne nagrywanie surowych sygnałów (EKG + rozszerzone strumienie ruchu/oddechu) z markerami do `app/recordings/<data>_<etykieta>/` (`meta.json` + pliki `.csv` gotowe pod Pandas/Python).
* **Replay (`#/replay`)** — odtwarzanie zapisanych sesji (0.25×–4×, przewijanie, pętla, markery) przez cały pipeline EKG + HRV bez podłączonego czujnika.

---

## Wymagania wstępne (jednorazowa instalacja na nowym komputerze)

1. **Node.js `>= 22.12 LTS`** (zalecane `22.18+` lub `24+`, żeby działały też testy TS `npm run test:hrv`) — [nodejs.org](https://nodejs.org/).
2. **Rust `>= 1.85`** (`cargo`, `rustc`) — instalacja przez [rustup.rs](https://rustup.rs/):
   * macOS / Linux:
     ```bash
     curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
     source "$HOME/.cargo/env"
     ```
   * Windows (PowerShell): pobierz i uruchom `rustup-init.exe` z [rustup.rs](https://rustup.rs/) (a następnie uruchom nowy terminal).
3. **Zależności systemowe Tauri v2 + Bluetooth (zależnie od systemu):**

### macOS (Apple Silicon / Intel)
```bash
xcode-select --install
```
> Przy pierwszym skanowaniu BLE system macOS poprosi o uprawnienie **Bluetooth** dla terminala/IDE (lub aplikacji) — zezwól w *Ustawienia systemowe → Prywatność i ochrona → Bluetooth*.

### Windows 10 / 11 (64-bit / x86_64)
1. Zainstaluj **Visual Studio Build Tools 2022** (z [visualstudio.microsoft.com/downloads](https://visualstudio.microsoft.com/visual-cpp-build-tools/)) i zaznacz pakiet **„Desktop development with C++”** (MSVC + Windows 10/11 SDK).
2. **Microsoft Edge WebView2** (jest domyślnie w Windows 11 i aktualnym Windows 10).
3. Upewnij się, że Bluetooth w systemie Windows jest włączony.

### Linux (Ubuntu / Debian)
```bash
sudo apt update
sudo apt install -y \
  build-essential curl wget file pkg-config \
  libssl-dev libgtk-3-dev libwebkit2gtk-4.1-dev \
  libayatana-appindicator3-dev librsvg2-dev \
  libdbus-1-dev bluez
```
> Usługa `bluetooth` musi działać (`sudo systemctl enable --now bluetooth`).

---

## Jak uruchomić projekt po sklonowaniu z GitHuba

```bash
git clone <adres-repozytorium>
cd templab/app

# 1. Instalacja zależności frontendu (React, Vite, Tauri CLI)
npm install

# 2. Uruchomienie pełnej aplikacji desktopowej z natywnym BLE (bez Pythona)
npm run tauri dev
```

*(Pierwsza kompilacja Rusta pobiera paczki z crates.io i trwa ok. 1–2 minuty; kolejne uruchomienia startują w kilka sekund).*

### Zbudowanie samodzielnej paczki instalacyjnej (release)
```bash
cd app
npm run tauri build
```
Gotowa aplikacja / instalator pojawi się w `app/src-tauri/target/release/bundle/`.

---

## Wszystkie przydatne polecenia (z katalogu `app/`)

| Polecenie | Co robi |
|---|---|
| `npm install` | Instaluje zależności JS/TS i `@tauri-apps/cli` |
| `npm run tauri dev` | Uruchamia aplikację desktopową Tauri (natywne BLE + Aidlab SDK + Recorder + Replay + HRV) |
| `npm run tauri build` | Buduje wersję produkcyjną aplikacji na bieżący system |
| `npm run dev` | Uruchamia sam frontend w przeglądarce (`http://localhost:1420`) — działa **Demo Mode** lub opcjonalny mostek Pythona |
| `npm run build` | Sprawdza typy TypeScript (`tsc`) i buduje produkcyjny bundle Vite |
| `npm run test:hrv` | Uruchamia testy matematyczne silnika HRV (dziedzina czasu, filtracja artefaktów, Poincaré, Lomb-Scargle PSD) |
| `npm run test:rust` | Uruchamia testy backendu Rust (FFI Aidlab SDK, ramki v3/v4, nagrywarka, odtwarzacz, schemat JSON) |

---

## Opcjonalnie: tryb przeglądarkowy z mostkiem Pythona (tylko jeśli nie używasz Tauri)

Python **nie jest wymagany** do normalnego uruchamiania aplikacji w Tauri. Jeśli chcesz jednak otworzyć interfejs w zwykłej przeglądarce (`http://localhost:1420`) z połączeniem BLE przez Pythona (wymagany Python `>= 3.10`):

```bash
cd app
python3 -m pip install -r bridge/requirements.txt   # na Windows: py -m pip install -r bridge/requirements.txt
npm run bridge                                      # Terminal 1: ws://127.0.0.1:8765
npm run dev                                         # Terminal 2: http://localhost:1420
```

Testy modułów Pythona (bez sprzętu):
```bash
cd app
python3 -m unittest discover -s bridge -p "test_*.py"
```

---

## Najczęstsze problemy przy pierwszym uruchomieniu

* **`cargo: command not found`** — po instalacji `rustup` uruchom ponownie terminal (albo wykonaj `source "$HOME/.cargo/env"` na macOS/Linux).
* **`Port 1420 is already in use`** — zamknij wcześniej otwarty proces `npm run dev` zanim odpalisz `npm run tauri dev` (Tauri samo uruchamia Vite na porcie `1420`).
* **Błąd wersji `edition 2024` w Cargo** — zaktualizuj Rusta: `rustup update stable`.
* **Brak urządzeń przy skanowaniu BLE** — sprawdź czy Aidmed One / Aidlab jest włączony, nie jest jednocześnie połączony z telefonem / innym programem (czujnik akceptuje 1 połączenie naraz) oraz czy aplikacja/terminal ma uprawnienia Bluetooth.
* **Błąd `npm run test:hrv` na starszym Node** — uruchom `node -v`; natywne testy `.ts` wymagają Node `>= 22.18` (lub `node --experimental-strip-types --test tests/hrv.test.ts` na Node `22.6–22.17`).

---

## Struktura repozytorium

```text
templab/
├── README.md                         # Instrukcja uruchomienia (ten plik)
├── .gitignore
└── app/
    ├── package.json                  # Skrypty i zależności frontendu
    ├── README.md                     # Szczegóły techniczne (architektura, format nagrań CSV)
    ├── src/
    │   ├── App.tsx                   # Live Monitor (EKG + HRV + parametry)
    │   ├── pages/
    │   │   ├── RecordPage.tsx        # Nagrywarka surowych danych (#/record)
    │   │   └── ReplayPage.tsx        # Odtwarzacz nagrań (#/replay)
    │   ├── components/
    │   │   ├── ECGMonitor.tsx        # Oscyloskop EKG 250 Hz (Canvas 60 FPS)
    │   │   └── HrvPanel.tsx          # Panel HRV (KPI, Poincaré, Lomb-Scargle PSD)
    │   └── services/
    │       ├── telemetry.ts          # Wybór transportu (natywny Tauri vs WS bridge)
    │       ├── ecgBuffer.ts          # Bufor kołowy poza stanem Reacta
    │       ├── ecgFilter.ts          # Filtr RBJ (HP 0.5 Hz, Notch 50/60 Hz, LP 40 Hz)
    │       ├── ecgSimulator.ts       # Generator syntetycznego EKG (Demo Mode)
    │       └── hrv/                  # Silnik HRV (filtr artefaktów, metryki, Lomb-Scargle)
    ├── tests/
    │   └── hrv.test.ts               # Testy jednostkowe silnika HRV
    ├── src-tauri/
    │   ├── Cargo.toml                # Zależności Rust (tauri, btleplug, dlopen2, tokio, chrono)
    │   ├── build.rs                  # Linkowanie / staging bibliotek Aidlab SDK per OS
    │   ├── tauri.conf.json           # Konfiguracja Tauri (+ tauri.windows/linux.conf.json)
    │   ├── vendor/aidlab/            # Natywne biblioteki Aidlab SDK (macOS/Win/Linux/iOS/Android)
    │   └── src/
    │       ├── aidlab/{ffi,core}.rs  # Bindingi C ABI + bezpieczny wrapper SDK
    │       ├── session.rs            # Aktor BLE + aktor Replay
    │       ├── recorder.rs           # Natywna nagrywarka CSV + meta.json
    │       ├── replay.rs             # Natywny odtwarzacz sesji
    │       └── messages.rs           # Schemat IPC (zgodny z src/types/telemetry.ts)
    └── bridge/                       # Opcjonalny mostek Pythona (tryb przeglądarkowy)
```
