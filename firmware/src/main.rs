//! Firmware Smart Irrigation — Kelompok 3 (Proposal Proyek Akhir 4 TRPL A)
//!
//! Target: ESP32 DevKit V1 (klasik/Xtensa, 30 pin) sesuai RAB proposal.
//! Komponen (persis dari proposal, tidak ditambah):
//!   - Capacitive Soil Moisture Sensor V1.2  -> ADC GPIO34
//!   - DHT22                                 -> GPIO4 (pull-up 10k)
//!   - Water Flow Sensor YF-S401 (5V)        -> pembagi 10k/20k -> GPIO27
//!   - Relay Module 1 Channel 5V             -> IN GPIO26 (aktif rendah)
//!   - Mini Water Pump DC 3-5V via relay dari adaptor 5V 2A
//!
//! Logika keputusan ada di crate `irrigation-core` (dapat dites di host);
//! file ini hanya driver hardware + jaringan Wi-Fi/HTTP ke backend Tim 1.
//!
//! STATUS: ditulis terhadap esp-hal 0.23 / esp-wifi 0.14. Belum terkompilasi
//! di mesin pengembang saat file ini dibuat (toolchain Xtensa belum terpasang
//! dan board belum tersambung). Lihat README.md bagian "Build & flash".

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use core::cell::RefCell;
use critical_section::Mutex as CriticalMutex;
use embassy_net::tcp::TcpSocket;
use embassy_net::{Ipv4Address, Stack};
use embassy_time::{Duration, Timer};
use esp_hal::adc::{Adc, AdcConfig, Attenuation, cali::Curve};
use esp_hal::clock::ClockControl;
use esp_hal::gpio::{Input, InputConfig, InputOutput, Level, Output, OutputConfig, Pull};
use esp_hal::peripherals::Peripherals;
use esp_hal::prelude::*;
use esp_hal::system::SystemControl;
use esp_hal::timer::timg::TimerGroup;
use irrigation_core::{
    apply_command, decode_dht22, DhtReading, FlowMeter, IrrigationController, Mode,
    SoilCalibration, telemetry_json, NOMINAL_PULSES_PER_LITRE,
};
use static_cell::StaticCell;

// ---------------------------------------------------------------------------
// Konfigurasi — sesuaikan sebelum flash (juga bisa lewat environment build)
// ---------------------------------------------------------------------------

const WIFI_SSID: &str = match option_env!("IRR_WIFI_SSID") {
    Some(v) => v,
    None => "GANTI_NAMA_WIFI",
};
const WIFI_PASSWORD: &str = match option_env!("IRR_WIFI_PASSWORD") {
    Some(v) => v,
    None => "ganti_kata_sandi_wifi",
};

/// Alamat server backend Tim 1 di LAN. Ganti sesuai server dashboard.
const SERVER_IP: [u8; 4] = [192, 168, 1, 100];
const SERVER_PORT: u16 = 8080;
const TELEMETRY_PATH: &str = "/api/irrigation/telemetry";
const COMMAND_PATH: &str = "/api/irrigation/command";

const SOIL_SAMPLE_MS: u64 = 1000;
const DHT_MIN_INTERVAL_MS: u64 = 2000; // DHT22 maksimal satu bacaan per 2 detik
const TELEMETRY_EVERY_MS: u64 = 5000;
const COMMAND_POLL_MS: u64 = 2000;
const LOOP_TICK_MS: u64 = 200;

// ---------------------------------------------------------------------------
// State bersama antar-task (flow counter di-interrupt oleh task tersendiri)
// ---------------------------------------------------------------------------

struct SharedState {
    controller: IrrigationController,
    flow: FlowMeter,
    window_pulses: u32,
    debit_lpm: f32,
}

static SHARED: CriticalMutex<RefCell<Option<SharedState>>> =
    CriticalMutex::new(RefCell::new(None));

fn shared_init() {
    critical_section::with(|cs| {
        let mut slot = SHARED.borrow_ref_mut(cs);
        if slot.is_none() {
            *slot = Some(SharedState {
                controller: IrrigationController::new(),
                flow: FlowMeter::new(NOMINAL_PULSES_PER_LITRE)
                    .expect("konstanta pulsa per liter harus valid"),
                window_pulses: 0,
                debit_lpm: 0.0,
            });
        }
    });
}

#[embassy_executor::task]
async fn flow_counter_task(mut signal: Input<'static>) {
    loop {
        if signal.wait_for_rising_edge().await.is_ok() {
            critical_section::with(|cs| {
                if let Some(state) = SHARED.borrow_ref_mut(cs).as_mut() {
                    state.window_pulses = state.window_pulses.saturating_add(1);
                }
            });
        }
    }
}

#[embassy_executor::task]
async fn net_task(
    mut runner: embassy_net::runner::Runner<'static, esp_wifi::wifi::WifiDevice<'static>>,
) {
    runner.run().await;
}

// ---------------------------------------------------------------------------
// Driver DHT22 (protokol satu kawat; dekode frame ada di irrigation-core)
// ---------------------------------------------------------------------------

fn wait_level(
    pin: &InputOutput<'_>,
    high: bool,
    timeout_us: u32,
) -> Option<esp_hal::time::Duration> {
    let start = esp_hal::time::Instant::now();
    loop {
        let now_high = pin.get_level() == Level::High;
        if now_high == high {
            return Some(start.elapsed());
        }
        if start.elapsed() > esp_hal::time::Duration::from_micros(timeout_us as u64) {
            return None;
        }
    }
}

fn read_dht22(pin: &mut InputOutput<'_>) -> Option<DhtReading> {
    use esp_hal::delay::Delay;
    let mut delay = Delay::new();

    // Sinyal mulai: tarik rendah 20 ms, lalu lepas (pull-up eksternal 10k).
    pin.set_high();
    pin.set_low();
    delay.delay_millis(20);
    pin.set_input_enable(true); // lepas garis; pull-up yang menahan tinggi

    // Respons sensor: rendah ~80us, tinggi ~80us.
    wait_level(pin, false, 200)?;
    wait_level(pin, true, 200)?;
    wait_level(pin, false, 200)?;

    let mut frame = [0u8; 5];
    for byte in frame.iter_mut() {
        let mut value = 0u8;
        for _ in 0..8 {
            // Bit 1 diawali pulsa tinggi ~70us; bit 0 ~26-28us.
            let high_time = wait_level(pin, true, 150)?;
            let _low_time = wait_level(pin, false, 150)?;
            value <<= 1;
            if high_time > esp_hal::time::Duration::from_micros(40) {
                value |= 1;
            }
        }
        *byte = value;
    }
    pin.set_output_enable(true);
    pin.set_high();
    decode_dht22(frame).ok()
}

// ---------------------------------------------------------------------------
// HTTP sederhana ke backend Tim 1 (tanpa TLS: jaringan LAN lokal prototipe)
// ---------------------------------------------------------------------------

fn ip_text() -> String {
    alloc::format!(
        "{}.{}.{}.{}",
        SERVER_IP[0], SERVER_IP[1], SERVER_IP[2], SERVER_IP[3]
    )
}

async fn http_post_json(stack: Stack<'static>, path: &str, body: &str) -> bool {
    let mut rx_buffer = [0u8; 512];
    let mut tx_buffer = [0u8; 1024];
    let mut socket = TcpSocket::new(stack, &mut rx_buffer, &mut tx_buffer);
    let addr = Ipv4Address::new(SERVER_IP[0], SERVER_IP[1], SERVER_IP[2], SERVER_IP[3]);
    if socket.connect((addr, SERVER_PORT)).await.is_err() {
        esp_println::println!("HTTP POST: tidak bisa terhubung ke server");
        return false;
    }
    let request = alloc::format!(
        "POST {path} HTTP/1.0\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        ip_text(),
        body.len()
    );
    let ok = socket.write_all(request.as_bytes()).await.is_ok();
    let _ = socket.flush().await;
    socket.close();
    let _ = socket.wait_close().await;
    ok
}

/// Ambil perintah dashboard. Backend menjawab teks polos body HTTP,
/// misalnya `AUTO`, `MANUAL_ON`, `MANUAL_OFF`, atau JSON singkat —
/// semuanya diuraikan `irrigation_core::apply_command`.
async fn http_get_command(stack: Stack<'static>) -> Option<String> {
    let mut rx_buffer = [0u8; 1024];
    let mut tx_buffer = [0u8; 512];
    let mut socket = TcpSocket::new(stack, &mut rx_buffer, &mut tx_buffer);
    let addr = Ipv4Address::new(SERVER_IP[0], SERVER_IP[1], SERVER_IP[2], SERVER_IP[3]);
    socket.connect((addr, SERVER_PORT)).await.ok()?;

    let request = alloc::format!(
        "GET {COMMAND_PATH} HTTP/1.0\r\nHost: {}\r\nConnection: close\r\n\r\n",
        ip_text()
    );
    socket.write_all(request.as_bytes()).await.ok()?;
    let _ = socket.flush().await;

    let mut response = String::new();
    let mut buf = [0u8; 128];
    loop {
        match socket.read(&mut buf).await {
            Ok(0) => break,
            Ok(n) => {
                if let Ok(text) = core::str::from_utf8(&buf[..n]) {
                    response.push_str(text);
                }
                if response.len() > 1024 {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    // Pisahkan body dari header HTTP.
    let body = match response.find("\r\n\r\n") {
        Some(pos) => response[pos + 4..].to_string(),
        None => response,
    };
    let body = body.trim().to_string();
    if body.is_empty() {
        None
    } else {
        Some(body)
    }
}

// ---------------------------------------------------------------------------
// Program utama
// ---------------------------------------------------------------------------

#[esp_hal::main]
async fn main(spawner: embassy_executor::Spawner) -> ! {
    let peripherals = Peripherals::take();
    let system = SystemControl::new(peripherals.SYSTEM);
    let _clocks = ClockControl::max(system.clock_control).freeze();

    esp_println::println!("Smart Irrigation Kelompok 3 — mulai");

    // --- Wi-Fi + jaringan -------------------------------------------------
    let timer_group = TimerGroup::new(peripherals.TIMG0);
    let init = esp_wifi::init(
        timer_group.timer0,
        esp_hal::rng::Rng::new(peripherals.RNG),
        system.radio_clock_control,
    )
    .expect("inisialisasi radio Wi-Fi gagal");

    let (mut wifi_controller, interfaces) = esp_wifi::wifi::new_with_mode(
        &peripherals.WIFI,
        timer_group.timer1,
        esp_wifi::wifi::WifiMode::Sta,
    )
    .expect("mode station Wi-Fi gagal");
    let station = interfaces.sta;

    let mut rng = esp_hal::rng::Rng::new(peripherals.RNG);
    let seed = ((rng.random() as u64) << 32) | rng.random() as u64;
    let net_config = embassy_net::Config::dhcpv4(Default::default());
    static NET_RESOURCES: StaticCell<embassy_net::StackResources<3>> = StaticCell::new();
    let (stack, runner) = embassy_net::new(
        station,
        net_config,
        NET_RESOURCES.init(embassy_net::StackResources::<3>::new()),
        seed,
    );
    spawner.spawn(net_task(runner)).ok();

    wifi_controller
        .set_configuration(&esp_wifi::wifi::WifiStaConfiguration::Client(
            esp_wifi::wifi::ClientConfiguration {
                ssid: WIFI_SSID,
                password: WIFI_PASSWORD,
                ..Default::default()
            },
        ))
        .expect("konfigurasi Wi-Fi gagal");
    wifi_controller.start_async().await.expect("Wi-Fi start gagal");

    // Coba tersambung; ulangi sampai berhasil (SSID/sandi salah = loop pesan).
    loop {
        match wifi_controller.connect_async().await {
            Ok(()) => break,
            Err(e) => {
                esp_println::println!("koneksi Wi-Fi gagal ({e:?}), coba lagi 2 detik");
                Timer::after(Duration::from_secs(2)).await;
            }
        }
    }
    esp_println::println!("Wi-Fi tersambung, menunggu DHCP...");
    stack.wait_config_up().await;
    if let Some(cfg) = stack.config_v4() {
        esp_println::println!("alamat IP: {}", cfg.address.address());
    }
    drop(init);

    // --- Hardware proposal -------------------------------------------------
    shared_init();

    // Kelembapan tanah: output kapasitif diumpan 3V3 agar aman untuk ADC ESP32.
    let mut adc_config = AdcConfig::default();
    let mut soil_pin = adc_config
        .enable_pin_with_calibration::<esp_hal::gpio::Gpio34, Curve>(
            peripherals.GPIO34,
            Attenuation::_11dB,
        );
    let mut adc = Adc::new(peripherals.ADC1, adc_config);
    let soil_cal = SoilCalibration::with_defaults();

    // Relay modul 5V umumnya aktif-rendah: HIGH = pompa mati (aman saat boot).
    let mut relay = Output::new(
        peripherals.GPIO26,
        Level::High,
        OutputConfig::default(),
    );

    // DHT22 satu kawat dengan pull-up eksternal 10k ke 3V3.
    let mut dht_pin = InputOutput::new(
        peripherals.GPIO4,
        Level::High,
        esp_hal::gpio::InputOutputConfig::default().with_pull(Pull::Up),
    );

    // YF-S401 mengeluarkan pulsa 5V; pembagi 10k (atas) / 20k (bawah)
    // menurunkannya ke ~3,3V sebelum masuk GPIO ESP32.
    let flow_signal = Input::new(
        peripherals.GPIO27,
        InputConfig::default().with_pull(Pull::None),
    );
    spawner.spawn(flow_counter_task(flow_signal)).ok();

    // --- Siklus utama -------------------------------------------------------
    let mut last_dht_ms: u64 = 0;
    let mut last_dht_reading: Option<DhtReading> = None;
    let mut last_telemetry_ms: u64 = 0;
    let mut last_command_ms: u64 = 0;
    let mut elapsed_ms: u64 = 0;

    loop {
        // 1) Kelembapan tanah.
        let soil_raw = nb::block!(adc.read_oneshot(&mut soil_pin)).unwrap_or(0);
        let soil_pct = soil_cal.percent(soil_raw);

        // 2) Suhu udara DHT22 (paling cepat tiap 2 detik sesuai datasheet).
        let mut dht_reading: Option<DhtReading> = None;
        if elapsed_ms >= last_dht_ms + DHT_MIN_INTERVAL_MS
            || (elapsed_ms == 0 && last_dht_ms == 0)
        {
            dht_reading = read_dht22(&mut dht_pin);
            last_dht_ms = elapsed_ms;
            esp_println::println!("DHT22: {:?}", dht_reading);
            if let Some(r) = dht_reading {
                last_dht_reading = Some(r);
            }
        }

        // 3) Debit & volume dari pulsa yang dikumpulkan task flow.
        let (window_pulses, debit_lpm, volume_litres) = critical_section::with(|cs| {
            let mut state = SHARED.borrow_ref_mut(cs);
            let state = state.as_mut().expect("state belum diinisialisasi");
            let pulses = state.window_pulses;
            state.window_pulses = 0;
            state.flow.add_pulses(pulses);
            let debit = state.flow.debit_litres_per_min(pulses, 1.0);
            state.debit_lpm = debit;
            (pulses, debit, state.flow.total_litres())
        });
        let _ = window_pulses;

        // 4) Keputusan pompa (hysteresis di irrigation-core) -> relay.
        let pump_on = critical_section::with(|cs| {
            let mut state = SHARED.borrow_ref_mut(cs);
            let state = state.as_mut().expect("state belum diinisialisasi");
            state.controller.update(Some(soil_pct))
        });
        if pump_on {
            relay.set_low(); // modul relay aktif-rendah
        } else {
            relay.set_high();
        }

        let mode = critical_section::with(|cs| {
            let state = SHARED.borrow_ref(cs);
            let state = state.as_ref().expect("state belum diinisialisasi");
            state.controller.mode()
        });

        // 5) Telemetri ke dashboard Tim 1 tiap 5 detik.
        if elapsed_ms >= last_telemetry_ms + TELEMETRY_EVERY_MS {
            last_telemetry_ms = elapsed_ms;
            let body = telemetry_json(
                Some(soil_pct),
                last_dht_reading,
                debit_lpm,
                volume_litres,
                pump_on,
                mode,
            );
            esp_println::println!("telemetri: {body}");
            http_post_json(stack, TELEMETRY_PATH, &body).await;
        }

        // 6) Perintah dashboard (AUTO/MANUAL/pump/ambang) tiap 2 detik.
        if elapsed_ms >= last_command_ms + COMMAND_POLL_MS {
            last_command_ms = elapsed_ms;
            if let Some(command) = http_get_command(stack).await {
                esp_println::println!("perintah: {command}");
                critical_section::with(|cs| {
                    if let Some(state) = SHARED.borrow_ref_mut(cs).as_mut() {
                        apply_command(&mut state.controller, &command);
                    }
                });
            }
        }

        Timer::after(Duration::from_millis(LOOP_TICK_MS)).await;
        elapsed_ms = elapsed_ms.saturating_add(LOOP_TICK_MS);
        let _ = SOIL_SAMPLE_MS; // tanah dibaca tiap putaran; konstanta dokumentasi
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    esp_println::println!("PANIC: {info}");
    loop {
        // sengaja berhenti di sini agar kegagalan terlihat di monitor serial
    }
}
