# Smart Irrigation — Kelompok 3 (4 TRPL A)

Firmware ESP32 dalam Rust untuk subsistem **Smart Irrigation** pada proposal
"Implementasi Teknologi IoT untuk Mendukung Sistem Smart Campus yang
Terintegrasi dengan Web/Apps" (Politeknik Manufaktur Negeri Bangka Belitung).

## Cara termudah sesuai proposal

Proposal hanya meminta ESP32 mengirim data kelembapan, suhu, debit, dan
volume air lewat Wi-Fi, menyalakan pompa saat tanah kering, dan mematikan
pompa saat tanah basah. Jadi rancangan paling mudah adalah **tepat komponen
dari RAB proposal Kelompok 3, tanpa tambahan apa pun**:

| Komponen (RAB proposal) | Jumlah | Fungsi di proyek ini |
|---|---:|---|
| ESP32 DevKit V1 | 1 dari 3 di RAB* | Otak: baca sensor, logika pompa, kirim Wi-Fi |
| Capacitive Soil Moisture Sensor V1.2 | 1 | Kelembapan media tanam (ADC) |
| DHT22 | 1 | Suhu udara sekitar tanaman |
| Water Flow Sensor YF-S401 | 1 | Debit dan volume air |
| Relay Module 1 Channel 5V | 1 | Saklar pompa (GPIO tidak langsung ke pompa) |
| Mini Water Pump DC 3–5V | 1 | Penyiraman |
| Adaptor 5V 2A | 1 | Daya pompa, relay, dan flow sensor |
| Resistor 10 kΩ dan 20 kΩ | 1 set | Pull-up DHT22 + pembagi tegangan YF-S401 |

\*Di RAB tertulis "ESP32 DevKit V1 — 3". Minta konfirmasi kelompok berapa
yang menjadi jatah Kelompok 3; firmware ini ditulis untuk **1 board**.

Sengaja **tidak** ditambah LCD, buzzer, atau sensor lain: itu kebutuhan
Kelompok 2/5, bukan Kelompok 3. Tampilan cukup dari dashboard Tim 1.

## Pemetaan kebutuhan proposal

| Butir proposal Kelompok 3 | Diimplementasikan di |
|---|---|
| 1. Baca kelembapan media tanam | `SoilCalibration::percent` + ADC GPIO34 |
| 2. Baca suhu dengan DHT22 | Driver satu-kawat GPIO4 + `decode_dht22` |
| 3. Debit & volume dari YF-S401 | Task pencatat pulsa GPIO27 + `FlowMeter` |
| 4. Pompa ON otomatis saat kering | `IrrigationController::update`, ambang bawah 35% |
| 5. Pompa OFF saat basah | Hysteresis, ambang atas 60% |
| 6. Kirim data lewat Wi-Fi | HTTP POST JSON tiap 5 detik ke backend Tim 1 |
| 7. Monitoring di dashboard | Kontrak API di bawah (dikerjakan Tim 1) |
| 8. Status pompa ON/OFF | Field `pump_on` pada JSON telemetri |
| Kontrol manual dari dashboard | `GET /api/irrigation/command` tiap 2 detik |
| Pengaturan ambang dari aplikasi | Perintah `dry_threshold`/`wet_threshold` |

Keamanan tambahan dari rancangan: bila bacaan tanah tidak valid, pompa
**dimatikan** (failsafe) supaya pompa tidak menyala terus-menerus.

## Wiring (ESP32 DevKit V1, 30 pin)

| Komponen | Sambungan | Catatan |
|---|---|---|
| Soil Moisture V1.2 | VCC → 3V3, AOUT → GPIO34, GND → GND | V1.2 diumpan 3,3V agar output aman untuk ADC ESP32. Ujung PCB kapasitif yang ditanam ke tanah, elektroniknya jangan terendam |
| DHT22 | VCC → 3V3, DATA → GPIO4, GND → GND, resistor 10kΩ DATA↔3V3 | Bila modul DHT22 Anda sudah punya pull-up bawaan, resistor ini boleh dilewati |
| YF-S401 | Merah (5V) → 5V adaptor, Hitam → GND, Kuning (sinyal) → resistor 10kΩ → GPIO27, dari node GPIO27 resistor 20kΩ → GND | Pembagi menurunkan pulsa 5V menjadi ~3,3V. Arah panah pada badan sensor mengikuti arah aliran: pompa → sensor → tanaman |
| Relay 1CH | VCC → 5V, IN → GPIO26, GND → GND | Modul relay 5V umumnya aktif-rendah; firmware menulis LOW untuk menyalakan pompa. Uji bunyi "klik" relay sebelum selang diisi air |
| Pompa | Adaptor 5V (+) → COM relay, NO relay → kabel (+) pompa, kabel (−) pompa → adaptor 5V (−) | Semua GND (ESP32, relay, adaptor, YF-S401) wajib menjadi satu titik yang sama |
| Daya ESP32 | USB laptop/powerbank | Rekomendasi: ESP32 tidak ikut adaptor pompa agar lonjakan arus pompa tidak membuat ESP32 restart (brownout). Adaptor khusus pompa+relay+flow sensor |

## Kontrak API ke Tim 1 (backend)

Firmware tidak tahu apa-apa soal struktur proyek Tim 1; cukup sepakati dua
endpoint HTTP polos di LAN. Alamat dan port diubah di konstanta
`SERVER_IP`/`SERVER_PORT` pada `firmware/src/main.rs`.

Telemetri dikirim setiap 5 detik:

```http
POST /api/irrigation/telemetry HTTP/1.0
Content-Type: application/json

{"soil_moisture_pct":42,"temperature_c":28.50,"humidity_pct":70.00,"flow_lpm":1.25,"volume_litres":3.500,"pump_on":true,"mode":"auto"}
```

Nilai sensor yang gagal dibaca dikirim sebagai `null`, bukan angka palsu.

Perintah dibaca firmware setiap 2 detik. Body jawaban backend boleh teks
polos atau JSON singkat; parser di `irrigation-core` menerima:

- `AUTO` atau `{"mode":"auto"}`
- `MANUAL_ON` / `MANUAL_OFF` atau `{"mode":"manual","pump":true}`
- `{"dry_threshold":30,"wet_threshold":65}` (keduanya dikirim bersama)

## Struktur proyek

```text
smart-irrigation-kelompok3/
├── irrigation-core/   Logika murni (kalibrasi, hysteresis, DHT, perintah, JSON) + unit test
├── scripts/           Helper Windows (windows-build-flash.ps1)
└── firmware/          Driver ESP32 DevKit V1: ADC, DHT22, pulsa flow, relay, Wi-Fi/HTTP
```

## Build & flash

Di laptop pengembangan (Linux Mint cocok):

1. Pasang Rust stable: `curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal`
2. Pasang toolchain ESP32 Xtensa (nightly khusus ESP) lewat `espup`,
   lalu alat flash-nya `espflash` — ikuti buku Rust ESP32 resmi Espressif.
3. Isi Wi-Fi lewat environment build (jangan tulis sandi di kode):

   ```bash
   cd firmware
   IRR_WIFI_SSID="NamaWifi" IRR_WIFI_PASSWORD="sandi" cargo build --release
   ```

4. Colok ESP32 via USB, lalu flash dan pantau serial:

   ```bash
   cargo run --release   # runner di .cargo/config.toml memakai espflash
   ```

Status saat proyek ini dibuat: logika inti teruji di host dengan
`cargo test` (lihat bawah). Firmware ESP32 **belum ter-compile/flash di
laptop ini** karena toolchain Xtensa belum terpasang dan board belum
tersambung USB — compile pertama dengan esp-hal 0.23 kemungkinan perlu
penyesuaian kecil pada API Wi-Fi bila versi crate berubah. Itu dicatat
terang-terangan, bukan disembunyikan.

## Cara pakai di Windows (native, tanpa WSL)

Di Windows 10/11 64-bit proyek ini dipakai secara native lewat
PowerShell. WSL2 **tidak diperlukan** — flashing lewat USB serial justru
lebih langsung di Windows, sedangkan di WSL2 perangkat USB harus
di-attach dulu dan espflash memiliki batasan khusus untuk peripheral
USB_SERIAL_JTAG.

### 1. Pasang prasyarat (sekali saja)

1. **Git for Windows** untuk clone repo (atau unduh ZIP dari GitHub).
2. **Rustup**: unduh `rustup-init.exe` dari situs resmi Rust dan jalankan
   dengan pilihan default (host MSVC `x86_64-pc-windows-msvc`).
3. **Visual Studio Build Tools** dengan workload *Desktop development
   with C++* — dibutuhkan linker `link.exe` saat `cargo install`.
   Tanpa ini biasanya muncul error `link.exe not found`.
   Python tidak wajib (itu hanya kebutuhan jalur ESP-IDF/C).

Setelah setiap pemasangan, tutup PowerShell lama dan buka yang baru agar
PATH ikut ter-refresh. Clone repo ke folder tanpa spasi, misalnya
`C:\dev\smart-irrigation-kelompok3`.

### 2. Pasang toolchain ESP32 dan espflash

Di PowerShell dari root repo:

```powershell
Invoke-WebRequest 'https://github.com/esp-rs/espup/releases/latest/download/espup-x86_64-pc-windows-msvc.exe' -OutFile .\espup.exe
.\espup.exe install -t esp32
rustup update stable
cargo install espflash --locked
```

- `espup install -t esp32` hanya memasang toolchain untuk ESP32 klasik
  (target proyek ini), jadi unduhannya lebih kecil daripada default semua chip.
- Di Windows, espup menyuntikkan environment variable ke sistem secara
  otomatis — tidak perlu `source` file seperti di Linux. Cukup tutup
  PowerShell lalu buka lagi.
- `cargo install espflash --locked` butuh rustc yang cukup baru; kalau
  ditolak karena versi, jalankan `rustup update stable` dulu.
- Pastikan `%USERPROFILE%\.cargo\bin` sudah ada di PATH (biasanya sudah
  diatur installer rustup).

### 3. Driver USB dan cek COM port

1. Colok ESP32 dengan kabel USB **data** (bukan charge-only).
2. Buka *Device Manager* → *Ports (COM & LPT)*. Board DevKit V1 akan
   muncul sebagai USB-SERIAL CH340 atau Silicon Labs CP210x, tergantung
   varian chip USB pada board. Bila muncul *Unknown device*, pasang
   driver sesuai chip tersebut (CH340 dari WCH / CP210x dari Silicon Labs).
3. Cek port dari PowerShell:

   ```powershell
   espflash list-ports
   ```

   Catat nomor portnya, misalnya `COM5`.

### 4. Build, flash, dan monitor

Cara paling mudah: script PowerShell yang sudah disediakan. Script
menanyakan SSID dan password (prompt password tersembunyi), menampilkan
daftar port, lalu build + flash + monitor dalam satu jalan:

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\windows-build-flash.ps1
```

Port tertentu bila perlu: tambahkan `-Port COM5` di belakang nama script.

Cara manual yang setara:

```powershell
cd firmware
$env:IRR_WIFI_SSID = "NamaWiFi"
$env:IRR_WIFI_PASSWORD = "PasswordWiFi"
$env:ESPFLASH_PORT = "COM5"   # hanya bila port tidak terdeteksi otomatis
cargo run --release
```

Catatan penting: nama dan password Wi-Fi dibaca saat compile
(`option_env!`). Bila firmware pernah ter-build dengan kredensial lama,
sentuh file sumbernya supaya ikut ter-build ulang dengan nilai baru:

```powershell
(Get-Item .\src\main.rs).LastWriteTime = Get-Date
```

Selama flashing, bila espflash gagal tersambung (*failed to connect*),
tahan tombol **BOOT** pada board saat proses koneksi dimulai. Monitor
serial berhenti dengan **Ctrl+C**. Alamat server Tim 1 tetap diganti di
konstanta `SERVER_IP` pada `firmware/src/main.rs` mengikuti IP server
di jaringan yang sama (cek dengan `ipconfig` di PC server).

## Tes logika inti (di laptop, tanpa ESP32)

```bash
cargo test --manifest-path irrigation-core/Cargo.toml
```

## Kalibrasi (wajib, sesuai kriteria pengujian proposal)

1. **Kelembapan tanah** — catat bacaan ADC pada media benar-benar kering
   (`DEFAULT_DRY_RAW`) dan pada media jenuh air (`DEFAULT_WET_RAW`), lalu
   ubah kedua konstanta di `irrigation-core/src/lib.rs`. Uji tiga keadaan:
   kering, lembap, basah.
2. **Debit/volume** — nyalakan pompa 30–60 detik, tampung airnya di wadah
   ukur, hitung pulsa selama itu dari monitor serial. Isi
   `NOMINAL_PULSES_PER_LITRE = pulsa terhitung / volume terukur (liter)`.
3. **Suhu** — bandingkan DHT22 dengan termometer pembanding pada tempat
   dan waktu yang sama.

## Daftar uji sesuai proposal (non-fungsional Kelompok 3)

- [ ] Respons pompa ≤3 detik setelah kondisi terdeteksi (poll perintah 2 dtk)
- [ ] Kelembapan menunjukkan perubahan kering → lembap → basah setelah kalibrasi
- [ ] Suhu DHT22 dekat termometer pembanding
- [ ] Volume terbaca dekat volume wadah ukur setelah kalibrasi flow
- [ ] Berjalan 30 menit tanpa restart
- [ ] ≥95 dari 100 pengiriman telemetri diterima backend Tim 1
- [ ] GPIO tidak terhubung langsung ke pompa (lewat relay)
- [ ] Sensor dan pompa bisa dilepas-pasang tanpa merombak rangkaian

## Plan B bila deadline mepet

Rust pada ESP32 klasik membutuhkan toolchain Xtensa nightly yang berat.
Bila demo lebih dulu dibutuhkan, jalur tercepat adalah Arduino IDE +
library DHT (Adafruit) + PubSubClient untuk membuktikan wiring dan sensor
hidup, kemudian porting logika yang sama ke Rust (logika di
`irrigation-core` sudah terpisah dari hardware agar portingnya tinggal
mengganti driver). Verifikasi wiring dan kalibrasi tidak berubah.

## Cara pakai tiap komponen (lengkap)

Semua komponen berasal dari RAB proposal Kelompok 3. Selain itu hanya
perlu barang stok lab yang umum ada: kabel USB data untuk ESP32, kabel
jumper, selang sesuai mulut pompa dan water flow sensor, ember, wadah
ukur, serta termometer pembanding untuk kalibrasi.

### 1. ESP32 DevKit V1 — pengendali utama

- Tugasnya membaca semua sensor, memutuskan pompa ON/OFF, lalu mengirim
  data lewat Wi-Fi. Tidak ada tampilan lokal pada subsistem ini.
- Pin yang dipakai: GPIO34 (tanah), GPIO4 (DHT22), GPIO27 (flow),
  GPIO26 (relay). Pin lain dibiarkan kosong.
- Dinyalakan lewat USB. Saat flashing gagal tersambung otomatis, tahan
  tombol **BOOT** saat espflash mulai, atau tekan **EN/RST** sekali.
- Untuk demo, beri daya ESP32 dari USB laptop/powerbank sendiri. Jangan
  digabung dengan pompa agar ESP32 tidak restart saat pompa menyala.

### 2. Capacitive Soil Moisture Sensor V1.2 — kelembapan tanah

- Sambungan: VCC → **3V3**, AOUT → GPIO34, GND → GND. Sensor diumpan
  3,3 V supaya outputnya aman untuk ADC ESP32.
- Cara pakai: tancapkan bagian probe PCB ke media tanam sampai batas
  yang tertera, bagian elektronik di atas media tetap kering — yang
  masuk tanah hanya ujung probe, bukan seluruh modul.
- Cara menguji: probe di udara bebas harus terbaca mendekati 0% (kering);
  sentuh probe dengan tangan/jari yang lembap nilainya naik; celupkan
  probe ke media jenuh air nilainya mendekati 100%.
- Kalibrasi: catat bacaan ADC saat media benar-benar kering dan saat
  benar-benar jenuh, lalu isi `DEFAULT_DRY_RAW`/`DEFAULT_WET_RAW`.

### 3. DHT22 — suhu udara sekitar tanaman

- Sambungan: VCC → 3V3, DATA → GPIO4, GND → GND, resistor **10 kΩ**
  antara DATA dan 3V3 sebagai pull-up (lewati bila modul sudah punya
  pull-up bawaan).
- Sensor tidak boleh dibaca lebih cepat dari satu kali per 2 detik;
  firmware sudah mengaturnya. Hasil gagal baca tampil sebagai `None`
  di monitor serial dan dikirim ke dashboard sebagai `null`.
- Cara menguji: bandingkan dengan termometer pada tempat dan waktu yang
  sama selama beberapa menit. Selisih kecil masih wajar untuk DHT22.
- Jauhkan dari percikan air pompa; sensor ini mengukur udara, bukan air.

### 4. Water Flow Sensor YF-S401 — debit dan volume

- Sambungan daya: kabel merah → 5V adaptor, hitam → GND. Sensor ini
  **wajib 5V**, tidak bisa dari pin 3V3.
- Sinyal (kabel kuning) mengeluarkan pulsa 5V, terlalu tinggi untuk
  GPIO ESP32. Turunkan dulu dengan pembagi tegangan: dari sensor →
  resistor **10 kΩ** → node → GPIO27, lalu dari node yang sama resistor
  **20 kΩ** → GND. Hasilnya 5V × 20/(10+20) ≈ 3,3V, aman untuk ESP32.
- Pasang pada selang dengan arah panah di badan sensor mengikuti arah
  aliran: **pompa → YF-S401 → tanaman/wadah**.
- Volume dihitung dari jumlah pulsa dibagi konstanta pulsa-per-liter;
  debit dihitung dari pulsa pada jendela waktu 1 detik. Konstanta
  bawaannya 210 pulsa/liter dan **wajib dikalibrasi**: jalankan pompa
  ke wadah ukur selama 30–60 detik, lalu
  `pulsa-per-liter = total pulsa / volume terukur (liter)`.

### 5. Relay Module 1 Channel 5V — saklar pompa

- Sambungan modul: VCC → 5V, IN → GPIO26, GND → GND. Daya relay harus
  5V, bukan 3V3 — kesalahan paling umum adalah relay tidak pernah
  berbunyi karena VCC diambil dari 3V3.
- Jalur daya pompa: adaptor 5V (+) → COM relay, NO relay → kabel (+)
  pompa, kabel (−) pompa → adaptor 5V (−).
- Modul relay ini aktif-rendah: firmware menulis LOW untuk menyalakan
  pompa. LED kecil pada modul ikut menyala sebagai tanda.
- Cara menguji tanpa air: saat probe tanah kering terbaca, relay harus
  berbunyi *klik* dalam ≤3 detik. GPIO ESP32 tidak pernah terhubung
  langsung ke pompa, sesuai kriteria keamanan proposal.
- Bila dipasok benar tetapi tetap tidak *klik*, periksa input modul
  terhadap logika 3,3V; beberapa modul butuh pengujian langsung sebelum
  dipasang ke pompa. Jangan menaikkan tegangan GPIO sebagai jalan pintas.

### 6. Mini Water Pump DC 3–5V — penyiraman

- Kabel (+) menuju NO relay, kabel (−) menuju negatif adaptor bersama.
- Selang hisap selalu berada di dalam ember air saat pengujian. Pompa
  mini tidak boleh berputar kering terlalu lama.
- Aliran keluar pompa menjadi input YF-S401, lalu ke tanaman atau wadah ukur.

### 7. Adaptor 5V 2A dan ground bersama

- Kutub (+) adaptor bercabang ke COM relay dan kabel merah YF-S401.
- Semua GND — ESP32, relay, YF-S401, dan pompa — wajib satu titik yang
  sama. Tanpa ground bersama, sinyal sensor dan relay tidak terbaca benar.
- Tandai kabel (+) dengan isolasi merah sebelum memotong kabel adaptor.
- Pisahkan daya ESP32 (USB) dari adaptor pompa untuk menghindari
  brownout saat pompa start.

### 8. Resistor 10 kΩ dan 20 kΩ

- **10 kΩ pertama** menjadi pull-up sinyal DHT22 ke 3V3.
- **10 kΩ + 20 kΩ** menjadi pembagi tegangan pulsa YF-S401 seperti
  dijelaskan pada nomor 4. Urutan 10k/20k tidak boleh tertukar: yang
  menuju GND harus 20 kΩ, kalau tertukar GPIO menerima ~1,67V dan
  pulsa tidak terbaca stabil.

## Urutan merakit dan menguji (paling aman)

1. Rakit semua elektronik dalam keadaan tidak berdaya.
2. Flash ESP32 lewat USB, buka monitor serial, pastikan Wi-Fi tersambung
   dan alamat IP tampil.
3. Uji DHT22 (suhu tampil) dan soil moisture (persen berubah saat probe
   disentuh tangan) tanpa menyalakan pompa.
4. Uji relay tanpa air: probe kering harus membuat relay *klik*,
   lalu matikan lagi dengan probe basah.
5. Baru pasang plumbing: ember → pompa → YF-S401 → wadah penampung.
6. Uji otomatis penuh: tanah kering memicu pompa dan flow tercatat,
   tanah basah menghentikan pompa.
7. Kalibrasi tanah dan flow, catat konsistensinya pada tiga keadaan
   media (kering, lembap, basah) dan volume wadah ukur.
8. Terakhir uji sistem: jalan 30 menit tanpa restart dan 100 kali
   pengiriman telemetri ke backend Tim 1 untuk syarat ≥95%.

## Troubleshooting

| Gejala | Penyebab umum | Yang diperiksa |
|---|---|---|
| Board tidak terdeteksi di USB | Kabel charge-only atau port kendor | Ganti kabel USB data, coba port lain, tekan EN |
| Flash gagal tersambung | ESP32 tidak masuk mode download | Tahan BOOT saat flashing mulai |
| Wi-Fi berputar gagal terus | SSID/sandi salah atau firmware lama ter-flash | Build ulang dengan env baru; sentuh `src/main.rs` agar ikut ter-build ulang |
| Kelembapan stuck 0% atau 100% | AOUT/VCC tertukar atau probe di luar media | Urutan kabel VCC/AOUT/GND dan posisi probe |
| DHT22 selalu `None` | Pull-up hilang atau DATA bukan GPIO4 | Resistor 10 kΩ DATA↔3V3 dan kabel tidak terlalu panjang |
| Flow selalu 0 | Arah aliran terbalik atau divider salah pasangan | Panah sensor searah aliran; 10k ke sensor, 20k ke GND |
| Relay tidak berbunyi | VCC relay dari 3V3, bukan 5V | Modul relay harus ke pin 5V/VBUS |
| ESP32 restart saat pompa menyala | Brownout karena satu adaptor | ESP32 pakai USB terpisah dari adaptor pompa |
| Telemetri gagal ke dashboard | Alamat server Tim 1 belum diganti/salah Wi-Fi | Samakan `SERVER_IP` dengan IP server, ESP32 dan server satu Wi-Fi |
