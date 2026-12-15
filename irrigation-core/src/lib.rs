//! Logika inti Smart Irrigation (Kelompok 3) — murni, tanpa driver hardware.
//!
//! Bagian OS/firmware yang bergantung pada ESP32 berada di crate
//! `smart-irrigation-esp32`; semua keputusan dan perhitungan di sini
//! dapat dites di laptop biasa dengan `cargo test`.

#![no_std]

extern crate alloc;

use alloc::format;
use alloc::string::{String, ToString};
use core::fmt;

/// Nilai nominal sensor. Tanah kering = ADC mentah tinggi, tanah basah = rendah.
pub const DEFAULT_DRY_RAW: u16 = 2800;
pub const DEFAULT_WET_RAW: u16 = 1300;

/// Pulsa per liter nominal YF-S401. **Wajib dikalibrasi** dengan wadah ukur
/// (kriteria pengujian proposal), konstanta ini hanya titik awal.
pub const NOMINAL_PULSES_PER_LITRE: f32 = 210.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigError {
    InvalidCalibration,
    InvalidFlowCalibration,
    InvalidThresholds,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let msg = match self {
            ConfigError::InvalidCalibration => "kalibrasi tanah tidak valid",
            ConfigError::InvalidFlowCalibration => "kalibrasi aliran tidak valid",
            ConfigError::InvalidThresholds => "ambang batas tidak valid",
        };
        f.write_str(msg)
    }
}

// ---------------------------------------------------------------------------
// Kelembapan tanah (Capacitive Soil Moisture Sensor V1.2, ADC ESP32)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SoilCalibration {
    dry_raw: u16,
    wet_raw: u16,
}

impl SoilCalibration {
    pub fn new(dry_raw: u16, wet_raw: u16) -> Result<Self, ConfigError> {
        if dry_raw == wet_raw {
            return Err(ConfigError::InvalidCalibration);
        }
        Ok(Self { dry_raw, wet_raw })
    }

    pub const fn with_defaults() -> Self {
        Self {
            dry_raw: DEFAULT_DRY_RAW,
            wet_raw: DEFAULT_WET_RAW,
        }
    }

    /// Ubah bacaan ADC mentah menjadi persen kelembapan 0..=100.
    /// `dry_raw` dipetakan ke 0%, `wet_raw` ke 100%, di luar itu dijepit.
    pub fn percent(&self, raw: u16) -> u8 {
        let dry = self.dry_raw as i32;
        let wet = self.wet_raw as i32;
        let span = dry - wet; // tidak nol (divalidasi di konstruktor)
        let pct = (dry - raw as i32) * 100 / span;
        pct.clamp(0, 100) as u8
    }
}

impl Default for SoilCalibration {
    fn default() -> Self {
        Self::with_defaults()
    }
}

// ---------------------------------------------------------------------------
// Aliran air (Water Flow Sensor YF-S401, pulsa Hall)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct FlowMeter {
    pulses_per_litre: f32,
    total_pulses: u64,
}

impl FlowMeter {
    pub fn new(pulses_per_litre: f32) -> Result<Self, ConfigError> {
        if !(pulses_per_litre > 0.0) || !pulses_per_litre.is_finite() {
            return Err(ConfigError::InvalidFlowCalibration);
        }
        Ok(Self {
            pulses_per_litre,
            total_pulses: 0,
        })
    }

    pub fn add_pulses(&mut self, pulses: u32) {
        self.total_pulses += pulses as u64;
    }

    pub fn total_pulses(&self) -> u64 {
        self.total_pulses
    }

    pub fn total_litres(&self) -> f32 {
        self.total_pulses as f32 / self.pulses_per_litre
    }

    pub fn litres_from_pulses(&self, pulses: u32) -> f32 {
        pulses as f32 / self.pulses_per_litre
    }

    /// Debit dalam liter/menit dari jumlah pulsa pada satu jendela waktu.
    pub fn debit_litres_per_min(&self, pulses: u32, window_secs: f32) -> f32 {
        if window_secs <= 0.0 {
            return 0.0;
        }
        self.litres_from_pulses(pulses) / (window_secs / 60.0)
    }
}

// ---------------------------------------------------------------------------
// Kontrol penyiraman dengan hysteresis (mode AUTO) + override MANUAL
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Auto,
    Manual,
}

impl Mode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Mode::Auto => "auto",
            Mode::Manual => "manual",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IrrigationController {
    mode: Mode,
    dry_threshold: u8,
    wet_threshold: u8,
    manual_pump_on: bool,
    pump_on: bool,
}

impl Default for IrrigationController {
    fn default() -> Self {
        Self {
            mode: Mode::Auto,
            dry_threshold: 35,
            wet_threshold: 60,
            manual_pump_on: false,
            pump_on: false,
        }
    }
}

impl IrrigationController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_pump_on(&self) -> bool {
        self.pump_on
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn dry_threshold(&self) -> u8 {
        self.dry_threshold
    }

    pub fn wet_threshold(&self) -> u8 {
        self.wet_threshold
    }

    pub fn set_thresholds(&mut self, dry: u8, wet: u8) -> Result<(), ConfigError> {
        if dry >= wet || wet > 100 {
            return Err(ConfigError::InvalidThresholds);
        }
        self.dry_threshold = dry;
        self.wet_threshold = wet;
        Ok(())
    }

    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        if mode == Mode::Manual {
            self.pump_on = self.manual_pump_on;
        }
    }

    pub fn set_manual_pump(&mut self, on: bool) {
        self.manual_pump_on = on;
        if self.mode == Mode::Manual {
            self.pump_on = on;
        }
    }

    /// Keputusan pompa untuk satu bacaan kelembapan.
    /// `None` = bacaan sensor tidak valid -> pompa dimatikan (failsafe,
    /// mencegah pompa menyala terus dan membanjiri media tanam).
    pub fn update(&mut self, moisture_pct: Option<u8>) -> bool {
        self.pump_on = match self.mode {
            Mode::Manual => self.manual_pump_on,
            Mode::Auto => match moisture_pct {
                None => false,
                Some(m) if m < self.dry_threshold => true,
                Some(m) if m >= self.wet_threshold => false,
                Some(_) => self.pump_on, // hysteresis: pertahankan keadaan
            },
        };
        self.pump_on
    }
}

// ---------------------------------------------------------------------------
// Perintah dari dashboard (Tim 1): teks sederhana atau JSON ringkas
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandAction {
    SetAuto,
    SetManual { on: bool },
    SetThresholds { dry: u8, wet: u8 },
    Ignored,
}

fn extract_int(compact_upper: &str, key_upper: &str) -> Option<u32> {
    let start = compact_upper.find(key_upper)? + key_upper.len();
    let rest = &compact_upper[start..];
    // lewati pemisah ":", "=", dan tanda kutip yang tersisa
    let rest = rest.trim_start_matches([':', '=', '"', '\'']);
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse().ok()
    }
}

/// Uraikan payload perintah. Format yang diterima:
/// `AUTO`, `MANUAL_ON`, `MANUAL_OFF`,
/// `{"mode":"auto"}`, `{"mode":"manual","pump":true}`,
/// `{"dry_threshold":30,"wet_threshold":65}` (keduanya dikirim bersama).
pub fn parse_command(payload: &str) -> CommandAction {
    let compact: String = payload
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_uppercase();

    if compact.contains("MANUAL_OFF") {
        return CommandAction::SetManual { on: false };
    }
    if compact.contains("MANUAL_ON") {
        return CommandAction::SetManual { on: true };
    }
    if compact.contains("\"MODE\":\"MANUAL\"") {
        if compact.contains("\"PUMP\":TRUE") || compact.contains("\"PUMP_ON\":TRUE") {
            return CommandAction::SetManual { on: true };
        }
        if compact.contains("\"PUMP\":FALSE") || compact.contains("\"PUMP_ON\":FALSE") {
            return CommandAction::SetManual { on: false };
        }
        return CommandAction::Ignored;
    }
    if compact == "AUTO" || compact.contains("\"MODE\":\"AUTO\"") {
        return CommandAction::SetAuto;
    }

    let dry = extract_int(&compact, "DRY_THRESHOLD").or_else(|| extract_int(&compact, "\"DRY\""));
    let wet = extract_int(&compact, "WET_THRESHOLD").or_else(|| extract_int(&compact, "\"WET\""));
    if let (Some(d), Some(w)) = (dry, wet) {
        if d <= 100 && w <= 100 {
            return CommandAction::SetThresholds {
                dry: d as u8,
                wet: w as u8,
            };
        }
    }
    CommandAction::Ignored
}

/// Terapkan payload perintah ke controller; mengembalikan aksi yang dijalankan.
pub fn apply_command(ctrl: &mut IrrigationController, payload: &str) -> CommandAction {
    let action = parse_command(payload);
    match action {
        CommandAction::SetAuto => ctrl.set_mode(Mode::Auto),
        CommandAction::SetManual { on } => {
            ctrl.set_mode(Mode::Manual);
            ctrl.set_manual_pump(on);
        }
        CommandAction::SetThresholds { dry, wet } => {
            let _ = ctrl.set_thresholds(dry, wet);
        }
        CommandAction::Ignored => {}
    }
    action
}

// ---------------------------------------------------------------------------
// DHT22: dekode frame 5 byte (pengukuran waktu ada di driver hardware)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DhtReading {
    pub temperature_c: f32,
    pub humidity_pct: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DhtError {
    Checksum,
}

pub fn decode_dht22(frame: [u8; 5]) -> Result<DhtReading, DhtError> {
    let checksum = frame[0]
        .wrapping_add(frame[1])
        .wrapping_add(frame[2])
        .wrapping_add(frame[3]);
    if checksum != frame[4] {
        return Err(DhtError::Checksum);
    }
    let humidity_pct = ((frame[0] as u16) << 8 | frame[1] as u16) as f32 / 10.0;
    let magnitude = (((frame[2] & 0x7F) as u16) << 8 | frame[3] as u16) as f32 / 10.0;
    let temperature_c = if frame[2] & 0x80 != 0 {
        -magnitude
    } else {
        magnitude
    };
    Ok(DhtReading {
        temperature_c,
        humidity_pct,
    })
}

// ---------------------------------------------------------------------------
// JSON telemetri untuk dashboard Tim 1
// ---------------------------------------------------------------------------

pub fn telemetry_json(
    soil_moisture_pct: Option<u8>,
    dht: Option<DhtReading>,
    debit_lpm: f32,
    volume_litres: f32,
    pump_on: bool,
    mode: Mode,
) -> String {
    fn opt_u8(v: Option<u8>) -> String {
        match v {
            Some(x) => x.to_string(),
            None => "null".to_string(),
        }
    }
    fn opt_f2(v: Option<f32>) -> String {
        match v {
            Some(x) => format!("{x:.2}"),
            None => "null".to_string(),
        }
    }
    format!(
        "{{\"soil_moisture_pct\":{},\"temperature_c\":{},\"humidity_pct\":{},\"flow_lpm\":{:.2},\"volume_litres\":{:.3},\"pump_on\":{},\"mode\":\"{}\"}}",
        opt_u8(soil_moisture_pct),
        opt_f2(dht.map(|d| d.temperature_c)),
        opt_f2(dht.map(|d| d.humidity_pct)),
        debit_lpm,
        volume_litres,
        pump_on,
        mode.as_str()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn soil_percent_endpoints_and_midpoint() {
        let cal = SoilCalibration::with_defaults();
        assert_eq!(cal.percent(DEFAULT_DRY_RAW), 0);
        assert_eq!(cal.percent(DEFAULT_WET_RAW), 100);
        assert_eq!(cal.percent(2050), 50);
    }

    #[test]
    fn soil_percent_is_clamped() {
        let cal = SoilCalibration::with_defaults();
        assert_eq!(cal.percent(4095), 0);
        assert_eq!(cal.percent(0), 100);
    }

    #[test]
    fn soil_calibration_rejects_equal_endpoints() {
        assert_eq!(
            SoilCalibration::new(100, 100),
            Err(ConfigError::InvalidCalibration)
        );
    }

    #[test]
    fn flow_volume_and_debit() {
        let mut flow = FlowMeter::new(210.0).unwrap();
        flow.add_pulses(210);
        assert_eq!(flow.total_litres(), 1.0);
        // 105 pulsa dalam 30 detik = 0,5 liter / 0,5 menit = 1 L/menit
        assert_eq!(flow.debit_litres_per_min(105, 30.0), 1.0);
        assert_eq!(flow.debit_litres_per_min(105, 0.0), 0.0);
    }

    #[test]
    fn flow_rejects_bad_calibration() {
        assert_eq!(
            FlowMeter::new(0.0),
            Err(ConfigError::InvalidFlowCalibration)
        );
        assert_eq!(
            FlowMeter::new(f32::NAN),
            Err(ConfigError::InvalidFlowCalibration)
        );
    }

    #[test]
    fn auto_mode_hysteresis() {
        let mut c = IrrigationController::new(); // kering 35, basah 60
        assert!(c.update(Some(20))); // di bawah kering -> ON
        assert!(c.update(Some(45))); // di antaranya -> tetap ON
        assert!(!c.update(Some(60))); // mencapai basah -> OFF
        assert!(!c.update(Some(45))); // tetap OFF
        assert!(!c.update(Some(35))); // pas di batas kering -> masih OFF
        assert!(c.update(Some(34))); // di bawah batas -> ON lagi
    }

    #[test]
    fn auto_mode_failsafe_when_reading_invalid() {
        let mut c = IrrigationController::new();
        assert!(c.update(Some(10)));
        assert!(!c.update(None));
    }

    #[test]
    fn manual_mode_overrides_auto() {
        let mut c = IrrigationController::new();
        c.set_mode(Mode::Manual);
        c.set_manual_pump(true);
        assert!(c.update(Some(90))); // basah, tetapi manual menang
        c.set_manual_pump(false);
        assert!(!c.update(Some(0)));
    }

    #[test]
    fn thresholds_must_be_ordered() {
        let mut c = IrrigationController::new();
        assert_eq!(
            c.set_thresholds(60, 35),
            Err(ConfigError::InvalidThresholds)
        );
        assert!(c.set_thresholds(30, 65).is_ok());
        assert_eq!(c.dry_threshold(), 30);
        assert_eq!(c.wet_threshold(), 65);
    }

    #[test]
    fn parse_text_commands() {
        assert_eq!(parse_command("AUTO"), CommandAction::SetAuto);
        assert_eq!(
            parse_command("MANUAL_ON"),
            CommandAction::SetManual { on: true }
        );
        assert_eq!(
            parse_command("MANUAL_OFF"),
            CommandAction::SetManual { on: false }
        );
        assert_eq!(parse_command("halo"), CommandAction::Ignored);
    }

    #[test]
    fn parse_json_commands() {
        assert_eq!(
            parse_command(r#"{"mode":"manual","pump":true}"#),
            CommandAction::SetManual { on: true }
        );
        assert_eq!(
            parse_command(r#"{"mode":"auto"}"#),
            CommandAction::SetAuto
        );
        assert_eq!(
            parse_command(r#"{"dry_threshold":30,"wet_threshold":65}"#),
            CommandAction::SetThresholds { dry: 30, wet: 65 }
        );
    }

    #[test]
    fn apply_command_updates_controller() {
        let mut c = IrrigationController::new();
        apply_command(&mut c, r#"{"dry_threshold":25,"wet_threshold":70}"#);
        assert_eq!(c.dry_threshold(), 25);
        apply_command(&mut c, "MANUAL_ON");
        assert_eq!(c.mode(), Mode::Manual);
        assert!(c.update(Some(100))); // manual ON menang atas bacaan basah
        apply_command(&mut c, "AUTO");
        assert!(!c.update(Some(100))); // kembali otomatis
    }

    #[test]
    fn dht22_decode_positive_temperature() {
        // kelembapan 65,0% (0x02,0x8A), suhu 25,5 C (0x00,0xFF), checksum 0x8B
        let frame = [0x02, 0x8A, 0x00, 0xFF, 0x8B];
        let r = decode_dht22(frame).unwrap();
        assert_eq!(r.humidity_pct, 65.0);
        assert_eq!(r.temperature_c, 25.5);
    }

    #[test]
    fn dht22_decode_negative_temperature() {
        // kelembapan 40,0% (0x01,0x90), suhu -5,0 C (0x80,0x32), checksum 0x43
        let frame = [0x01, 0x90, 0x80, 0x32, 0x43];
        let r = decode_dht22(frame).unwrap();
        assert_eq!(r.humidity_pct, 40.0);
        assert_eq!(r.temperature_c, -5.0);
    }

    #[test]
    fn dht22_rejects_bad_checksum() {
        let frame = [0x02, 0x8A, 0x00, 0xFF, 0x00];
        assert_eq!(decode_dht22(frame), Err(DhtError::Checksum));
    }

    #[test]
    fn telemetry_json_shape() {
        let s = telemetry_json(
            Some(42),
            Some(DhtReading {
                temperature_c: 28.5,
                humidity_pct: 70.0,
            }),
            1.25,
            3.5,
            true,
            Mode::Auto,
        );
        assert!(s.contains("\"soil_moisture_pct\":42"));
        assert!(s.contains("\"temperature_c\":28.50"));
        assert!(s.contains("\"pump_on\":true"));
        assert!(s.contains("\"mode\":\"auto\""));

        let empty = telemetry_json(None, None, 0.0, 0.0, false, Mode::Manual);
        assert!(empty.contains("\"soil_moisture_pct\":null"));
        assert!(empty.contains("\"temperature_c\":null"));
    }
}
