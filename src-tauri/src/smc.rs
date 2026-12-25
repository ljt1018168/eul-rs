//! Minimal Apple SMC (System Management Control) reader via IOKit FFI,
//! ported from the classic `smc.c` (devnull / smcFanControl) userland client.
//!
//! Strategy: at startup we enumerate the SMC key table once, then classify
//! temperature keys by prefix:
//!   - "Tp" / "TPD": CPU performance domains (P-cores) on Apple Silicon
//!   - "Tg": GPU on Apple Silicon
//!   - "Ts": SoC / system
//!   - "TB": battery (laptops)
//! Intel fallback keys are probed if the AS prefixes yield nothing.
//! Fans are read via FNum / F{n}Ac / F{n}Mn / F{n}Mx.

use serde_json::{json, Value};
use std::ffi::{c_char, c_void};

const KERNEL_INDEX_SMC: u32 = 2;
const SMC_CMD_READ_KEYINFO: u8 = 9;
const SMC_CMD_READ_BYTES: u8 = 5;
const SMC_CMD_READ_INDEX: u8 = 8;

/// Mirrors `SMCKeyData_t` from smc.c (verified clang ABI: 80 bytes):
/// key(4) + vers(6) + pad(2) + pLimitData(16) + keyInfo(12) + result/status/data8(3+1) + data32(4) + bytes(32)
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct KeyData {
    key: u32,
    _pad0: [u8; 24], // 4..28
    key_info: KeyInfo, // 28..40
    result: i8,
    status: i8,
    data8: i8,
    _pad1: u8,
    data32: u32, // 44..48
    bytes: [u8; 32], // 48..80
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct KeyInfo {
    data_size: u32,
    data_type: u32,
    data_attributes: i8,
    _pad: [u8; 3],
}

const _: () = assert!(std::mem::size_of::<KeyData>() == 80);

// ---- IOKit FFI ----
#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IOServiceGetMatchingServices(
        master_port: u32,
        matching: *mut c_void,
        existing: *mut u32,
    ) -> i32;
    fn IOServiceMatching(name: *const c_char) -> *mut c_void;
    fn IOIteratorNext(iterator: u32) -> u32;
    fn IOObjectRelease(object: u32) -> i32;
    fn IOServiceOpen(
        service: u32,
        owning_task: u32,
        connect_type: u32,
        connection: *mut u32,
    ) -> i32;
    fn IOServiceClose(connection: u32) -> i32;
    fn IOConnectCallStructMethod(
        connection: u32,
        selector: u32,
        input: *const c_void,
        input_cnt: usize,
        output: *mut c_void,
        output_cnt: *mut usize,
    ) -> i32;
    fn mach_task_self() -> u32;
}

pub struct SmcConn {
    conn: u32,
}

fn key_to_u32(key: &str) -> u32 {
    let b = key.as_bytes();
    (b[0] as u32) << 24 | (b[1] as u32) << 16 | (b[2] as u32) << 8 | b[3] as u32
}

fn u32_to_type(v: u32) -> String {
    let bytes = [(v >> 24) as u8, (v >> 16) as u8, (v >> 8) as u8, v as u8];
    String::from_utf8_lossy(&bytes).to_string()
}

impl SmcConn {
    fn call(&mut self, input: &mut KeyData, output: &mut KeyData) -> i32 {
        let mut out_size = std::mem::size_of::<KeyData>();
        unsafe {
            IOConnectCallStructMethod(
                self.conn,
                KERNEL_INDEX_SMC,
                input as *mut KeyData as *const c_void,
                std::mem::size_of::<KeyData>(),
                output as *mut KeyData as *mut c_void,
                &mut out_size,
            )
        }
    }

    fn get_key_info(&mut self, key: u32, info: &mut KeyInfo) -> bool {
        let mut input = KeyData::default();
        let mut output = KeyData::default();
        input.key = key;
        input.data8 = SMC_CMD_READ_KEYINFO as i8;
        if self.call(&mut input, &mut output) == 0 {
            *info = output.key_info;
            true
        } else {
            false
        }
    }

    fn read_key_raw(&mut self, key: &str) -> Option<(String, [u8; 32])> {
        let key_id = key_to_u32(key);
        let mut info = KeyInfo::default();
        if !self.get_key_info(key_id, &mut info) || info.data_size == 0 {
            return None;
        }
        let mut input = KeyData::default();
        let mut output = KeyData::default();
        input.key = key_id;
        input.data8 = SMC_CMD_READ_BYTES as i8;
        input.key_info = info;
        if self.call(&mut input, &mut output) != 0 {
            return None;
        }
        Some((u32_to_type(info.data_type), output.bytes))
    }

    /// Read key at index in the SMC key table (SMC_CMD_READ_INDEX).
    fn read_key_at_index(&mut self, index: u32) -> Option<String> {
        let mut input = KeyData::default();
        let mut output = KeyData::default();
        input.data8 = SMC_CMD_READ_INDEX as i8;
        input.data32 = index;
        if self.call(&mut input, &mut output) != 0 {
            return None;
        }
        Some(u32_to_type(output.key))
    }

    /// Read a key and decode common SMC data types into f64.
    pub fn read_f64(&mut self, key: &str) -> Option<f64> {
        let (dtype, b) = self.read_key_raw(key)?;
        let v = match dtype.as_str() {
            "flt " => f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
            "fpe2" => (((b[0] as u32) << 8) | b[1] as u32) as f64 / 4.0,
            "sp78" => (b[0] as i32 * 256 + b[1] as i32) as f64 / 256.0,
            "ui8 " => b[0] as f64,
            "ui16" => (((b[0] as u32) << 8) | b[1] as u32) as f64,
            "ui32" => (((b[0] as u32) << 24) | ((b[1] as u32) << 16) | ((b[2] as u32) << 8) | b[3] as u32) as f64,
            _ => return None,
        };
        if v.is_finite() {
            Some(v)
        } else {
            None
        }
    }

    /// Enumerate all keys (diagnostics).
    pub fn list_all_keys(&mut self) -> Vec<String> {
        let Some(count) = read_key_count(self) else { return vec![] };
        let mut keys = Vec::new();
        for i in 0..count.min(2048) {
            if let Some(k) = self.read_key_at_index(i as u32) {
                if k.chars().all(|c| c.is_ascii_graphic()) {
                    keys.push(k);
                }
            }
        }
        keys
    }
}

/// Open a connection to the AppleSMC service. `None` when unavailable.
pub fn connect() -> Option<SmcConn> {
    unsafe {
        let matching = IOServiceMatching(c"AppleSMC".as_ptr());
        if matching.is_null() {
            return None;
        }
        let mut iterator: u32 = 0;
        if IOServiceGetMatchingServices(0, matching, &mut iterator) != 0 {
            return None;
        }
        let device = IOIteratorNext(iterator);
        IOObjectRelease(iterator);
        if device == 0 {
            return None;
        }
        let mut conn: u32 = 0;
        let kr = IOServiceOpen(device, mach_task_self(), 0, &mut conn);
        IOObjectRelease(device);
        if kr != 0 {
            return None;
        }
        Some(SmcConn { conn })
    }
}

impl Drop for SmcConn {
    fn drop(&mut self) {
        if self.conn != 0 {
            unsafe { IOServiceClose(self.conn) };
        }
    }
}

/// One-shot SMC monitor: discovers keys at startup, then reads a fixed set.
pub struct SmcMon {
    conn: SmcConn,
    temp_keys: Vec<String>, // (prefix group -> keys) tracked as flat list
    fan_count: usize,
}

pub fn open() -> Option<SmcMon> {
    let mut conn = connect()?;
    // Enumerate the key table once and classify temperature keys by prefix.
    let count = read_key_count(&mut conn)?;
    let mut cpu: Vec<String> = vec![];
    let mut gpu: Vec<String> = vec![];
    let mut soc: Vec<String> = vec![];
    let mut bat: Vec<String> = vec![];
    for i in 0..count.min(2048) {
        let Some(k) = conn.read_key_at_index(i as u32) else { continue };
        if !k.chars().all(|c| c.is_ascii_graphic()) {
            continue;
        }
        if k.starts_with("Tp") || k.starts_with("TPD") {
            cpu.push(k);
        } else if k.starts_with("Tg") || k.starts_with("TG") {
            gpu.push(k);
        } else if k.starts_with("Ts") {
            soc.push(k);
        } else if k.starts_with("TB") {
            bat.push(k);
        }
    }
    // Intel-era fallbacks when the AS-style prefixes found nothing.
    if cpu.is_empty() {
        cpu = ["TC0P", "TC0D", "TC0E", "TC0F", "TC0H", "TC0X", "TW0P"]
            .iter().map(|s| s.to_string()).collect();
    }
    if gpu.is_empty() {
        gpu = ["TG0P", "TG0D", "TG0J", "TG0L"].iter().map(|s| s.to_string()).collect();
    }
    if bat.is_empty() {
        bat = ["TB1T", "TB2T", "TB0T"].iter().map(|s| s.to_string()).collect();
    }
    let fan_count = conn.read_f64("FNum").map(|v| v as usize).unwrap_or(0).min(10);
    let mut temp_keys = cpu;
    temp_keys.extend(gpu);
    temp_keys.extend(soc);
    temp_keys.extend(bat);
    Some(SmcMon { conn, temp_keys, fan_count })
}

fn read_key_count(conn: &mut SmcConn) -> Option<usize> {
    let v = conn.read_f64("#KEY")?;
    Some(v as usize)
}

impl SmcMon {
    /// Read temperature and fan snapshot.
    pub fn read(&mut self) -> Value {
        let mut vals: std::collections::HashMap<String, Option<f64>> =
            std::collections::HashMap::new();
        for k in &self.temp_keys {
            let v = self
                .conn
                .read_f64(k)
                .filter(|v| *v > 0.0 && *v < 110.0);
            vals.insert(k.clone(), v);
        }
        let pick = |pred: &dyn Fn(&str) -> bool| -> Option<f64> {
            vals.iter()
                .filter(|(k, v)| pred(k) && v.is_some())
                .map(|(_, v)| v.unwrap())
                .fold(None, |acc, v| Some(acc.map_or(v, |a: f64| a.max(v))))
        };
        let cpu = pick(&|k| k.starts_with("Tp") || k.starts_with("TPD") || k.starts_with("TC"));
        let gpu = pick(&|k| k.starts_with("Tg") || k.starts_with("TG"));
        let soc = pick(&|k| k.starts_with("Ts"));
        let battery = pick(&|k| k.starts_with("TB"));

        let mut fans = Vec::new();
        for i in 0..self.fan_count {
            if let Some(rpm) = self.conn.read_f64(&format!("F{}Ac", i)).filter(|v| *v > 0.0) {
                let min = self.conn.read_f64(&format!("F{}Mn", i));
                let max = self.conn.read_f64(&format!("F{}Mx", i));
                fans.push(json!({
                    "id": i,
                    "rpm": rpm.round() as i64,
                    "min": min.map(|v| v.round() as i64),
                    "max": max.map(|v| v.round() as i64),
                }));
            }
        }

        let round = |v: Option<f64>| v.map(|x| (x * 10.0).round() / 10.0);
        json!({
            "available": true,
            "cpu": round(cpu),
            "gpu": round(gpu),
            "soc": round(soc),
            "battery": round(battery),
            "fans": fans,
        })
    }
}
