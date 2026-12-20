//! CPU, RAM and network readings. Sampled only while the notch is expanded.

use windows::Win32::Foundation::FILETIME;
use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::System::SystemInformation::{GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;

#[derive(Default)]
pub struct Stats {
    pub cpu: f32,      // 0..1
    pub ram_used: f32, // GB
    pub ram_total: f32,
    pub down: f64, // bytes per second
    pub up: f64,
    last_cpu: Option<(u64, u64)>, // (idle, total)
    last_net: Option<(u64, u64, u64)>, // (in, out, tick ms)
}

fn ft(f: FILETIME) -> u64 { (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64 }

impl Stats {
    /// Forget previous samples, so rates restart cleanly after the notch was closed.
    pub fn reset(&mut self) { self.last_cpu = None; self.last_net = None; }

    pub fn sample(&mut self) {
        unsafe {
            let (mut idle, mut kern, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
            if GetSystemTimes(Some(&mut idle), Some(&mut kern), Some(&mut user)).is_ok() {
                let (i, t) = (ft(idle), ft(kern) + ft(user)); // kernel time includes idle
                if let Some((li, lt)) = self.last_cpu {
                    let dt = t.saturating_sub(lt);
                    if dt > 0 { self.cpu = 1.0 - (i.saturating_sub(li)) as f32 / dt as f32; }
                }
                self.last_cpu = Some((i, t));
            }

            let mut m = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
            if GlobalMemoryStatusEx(&mut m).is_ok() {
                let gb = 1024.0 * 1024.0 * 1024.0;
                self.ram_total = m.ullTotalPhys as f32 / gb;
                self.ram_used = (m.ullTotalPhys - m.ullAvailPhys) as f32 / gb;
            }

            let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
            if GetIfTable2(&mut table).is_ok() && !table.is_null() {
                let n = (*table).NumEntries as usize;
                let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), n);
                let (mut rx, mut tx) = (0u64, 0u64);
                for r in rows {
                    let flags = r.InterfaceAndOperStatusFlags._bitfield;
                    let hardware = flags & 1 != 0;
                    let filter = flags & 2 != 0;
                    if hardware && !filter && r.OperStatus == IfOperStatusUp {
                        rx += r.InOctets;
                        tx += r.OutOctets;
                    }
                }
                FreeMibTable(table as _);
                let now = GetTickCount64();
                if let Some((lr, lt, lms)) = self.last_net {
                    let secs = (now - lms).max(1) as f64 / 1000.0;
                    self.down = rx.saturating_sub(lr) as f64 / secs;
                    self.up = tx.saturating_sub(lt) as f64 / secs;
                }
                self.last_net = Some((rx, tx, now));
            }
        }
        self.cpu = self.cpu.clamp(0.0, 1.0);
    }
}

pub fn rate(bps: f64) -> String {
    let kb = bps / 1024.0;
    if kb < 1000.0 { format!("{:.0} KB/s", kb) } else { format!("{:.1} MB/s", kb / 1024.0) }
}
