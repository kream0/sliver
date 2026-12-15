//! Live CPU and memory of this computer, for `@source sys = { system: "stats" }`. The reading
//! stays on the machine: it goes into the workspace state, never into a prompt.

use serde_json::{Value, json};
use std::time::Duration;

/// Ticks of one core: busy (user, system, nice) and total.
#[derive(Debug, Clone, Copy, Default)]
struct Ticks {
    busy: u64,
    total: u64,
}

/// CPU over a 300 ms window, memory and load average.
pub async fn read_system_stats() -> Result<Value, String> {
    let before = cpu_ticks()?;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let after = cpu_ticks()?;
    let percent = |a: &Ticks, b: &Ticks| {
        let total = b.total.saturating_sub(a.total);
        if total == 0 { 0.0 } else { b.busy.saturating_sub(a.busy) as f64 * 100.0 / total as f64 }
    };
    let cores: Vec<f64> = before.iter().zip(&after).map(|(a, b)| round1(percent(a, b))).collect();
    let sum = |t: &[Ticks]| t.iter().fold(Ticks::default(), |acc, c| Ticks { busy: acc.busy + c.busy, total: acc.total + c.total });
    let cpu = round1(percent(&sum(&before), &sum(&after)));
    let (used, total) = memory()?;
    let gb = |b: u64| round1(b as f64 / 1_073_741_824.0);
    Ok(json!({
        "cpu": cpu,
        "cores": cores,
        "core_count": before.len(),
        "mem_used_gb": gb(used),
        "mem_total_gb": gb(total),
        "mem_percent": if total == 0 { 0.0 } else { round1(used as f64 * 100.0 / total as f64) },
        "load": load_average(),
    }))
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

#[cfg(unix)]
fn load_average() -> Vec<f64> {
    let mut l = [0f64; 3];
    // SAFETY: `l` holds the three values getloadavg writes.
    let n = unsafe { libc::getloadavg(l.as_mut_ptr(), 3) };
    if n == 3 { l.iter().map(|v| (v * 100.0).round() / 100.0).collect() } else { Vec::new() }
}

#[cfg(not(unix))]
fn load_average() -> Vec<f64> {
    Vec::new()
}

#[cfg(target_os = "macos")]
#[allow(deprecated)]
fn cpu_ticks() -> Result<Vec<Ticks>, String> {
    let mut count: libc::natural_t = 0;
    let mut info: libc::processor_info_array_t = std::ptr::null_mut();
    let mut info_count: libc::mach_msg_type_number_t = 0;
    // SAFETY: host_processor_info allocates `info` (count entries of processor_cpu_load_info),
    // read once and released with vm_deallocate.
    unsafe {
        let kr = libc::host_processor_info(
            libc::mach_host_self(),
            libc::PROCESSOR_CPU_LOAD_INFO,
            &mut count,
            &mut info,
            &mut info_count,
        );
        if kr != libc::KERN_SUCCESS || info.is_null() {
            return Err(format!("host_processor_info failed ({kr})"));
        }
        let loads = std::slice::from_raw_parts(info as *const libc::processor_cpu_load_info, count as usize);
        let out = loads
            .iter()
            .map(|l| {
                let t = l.cpu_ticks;
                let busy = t[libc::CPU_STATE_USER as usize] as u64
                    + t[libc::CPU_STATE_SYSTEM as usize] as u64
                    + t[libc::CPU_STATE_NICE as usize] as u64;
                Ticks { busy, total: busy + t[libc::CPU_STATE_IDLE as usize] as u64 }
            })
            .collect();
        libc::vm_deallocate(
            libc::mach_task_self(),
            info as libc::vm_address_t,
            info_count as libc::vm_size_t * std::mem::size_of::<libc::integer_t>() as libc::vm_size_t,
        );
        Ok(out)
    }
}

/// Used memory as Activity Monitor counts it: app memory, wired and compressed.
#[cfg(target_os = "macos")]
#[allow(deprecated)]
fn memory() -> Result<(u64, u64), String> {
    // SAFETY: host_statistics64 fills `stats` up to `count` integers; sysctlbyname writes one u64.
    unsafe {
        let mut stats: libc::vm_statistics64 = std::mem::zeroed();
        let mut count = libc::HOST_VM_INFO64_COUNT;
        let kr = libc::host_statistics64(
            libc::mach_host_self(),
            libc::HOST_VM_INFO64,
            &mut stats as *mut _ as libc::host_info64_t,
            &mut count,
        );
        if kr != libc::KERN_SUCCESS {
            return Err(format!("host_statistics64 failed ({kr})"));
        }
        let page = libc::vm_page_size as u64;
        let app = (stats.internal_page_count as u64).saturating_sub(stats.purgeable_count as u64);
        let used = (app + stats.wire_count as u64 + stats.compressor_page_count as u64) * page;
        let mut total: u64 = 0;
        let mut len = std::mem::size_of::<u64>();
        let rc = libc::sysctlbyname(
            c"hw.memsize".as_ptr(),
            &mut total as *mut u64 as *mut libc::c_void,
            &mut len,
            std::ptr::null_mut(),
            0,
        );
        if rc != 0 {
            return Err("sysctl hw.memsize failed".to_string());
        }
        Ok((used, total))
    }
}

#[cfg(target_os = "linux")]
fn cpu_ticks() -> Result<Vec<Ticks>, String> {
    let text = std::fs::read_to_string("/proc/stat").map_err(|e| format!("/proc/stat: {e}"))?;
    Ok(text
        .lines()
        .filter(|l| l.starts_with("cpu") && l.as_bytes().get(3).is_some_and(u8::is_ascii_digit))
        .map(|l| {
            let v: Vec<u64> = l.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
            let total: u64 = v.iter().take(8).sum();
            let idle = v.get(3).copied().unwrap_or(0) + v.get(4).copied().unwrap_or(0);
            Ticks { busy: total.saturating_sub(idle), total }
        })
        .collect())
}

#[cfg(target_os = "linux")]
fn memory() -> Result<(u64, u64), String> {
    let text = std::fs::read_to_string("/proc/meminfo").map_err(|e| format!("/proc/meminfo: {e}"))?;
    let kb = |key: &str| {
        text.lines()
            .find(|l| l.starts_with(key))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0)
            * 1024
    };
    let total = kb("MemTotal:");
    Ok((total.saturating_sub(kb("MemAvailable:")), total))
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn cpu_ticks() -> Result<Vec<Ticks>, String> {
    Err("system stats are read on macOS and Linux only".to_string())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn memory() -> Result<(u64, u64), String> {
    Err("system stats are read on macOS and Linux only".to_string())
}

/// The busiest processes: the 50 largest in memory and the 50 busiest in CPU, sorted by memory.
pub async fn read_processes() -> Result<Value, String> {
    let out = tokio::process::Command::new("ps")
        .args(["axo", "pid=,rss=,%cpu=,%mem=,comm="])
        .output()
        .await
        .map_err(|e| format!("ps: {e}"))?;
    if !out.status.success() {
        return Err(format!("ps exited with {}", out.status));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut rows: Vec<(u64, u64, f64, f64, String)> = text
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let pid = parts.next()?.parse().ok()?;
            let rss_kb = parts.next()?.parse().ok()?;
            let cpu = parts.next()?.replace(',', ".").parse().ok()?;
            let mem = parts.next()?.replace(',', ".").parse().ok()?;
            let comm = parts.collect::<Vec<_>>().join(" ");
            let name = comm.rsplit('/').next().unwrap_or(&comm).to_string();
            Some((pid, rss_kb, cpu, mem, name))
        })
        .collect();
    let mut keep = std::collections::BTreeSet::new();
    rows.sort_by(|a, b| b.2.total_cmp(&a.2));
    keep.extend(rows.iter().take(50).map(|r| r.0));
    rows.sort_by(|a, b| b.1.cmp(&a.1));
    keep.extend(rows.iter().take(50).map(|r| r.0));
    Ok(Value::Array(
        rows.into_iter()
            .filter(|r| keep.contains(&r.0))
            .map(|(pid, rss_kb, cpu, mem, name)| {
                json!({
                    "pid": pid,
                    "name": name,
                    "cpu": round1(cpu),
                    "mem_mb": round1(rss_kb as f64 / 1024.0),
                    "mem_gb": (rss_kb as f64 / 1_048_576.0 * 100.0).round() / 100.0,
                    "mem_percent": round1(mem),
                })
            })
            .collect(),
    ))
}

/// Space of the start volume and of the other local volumes.
pub async fn read_disks() -> Result<Value, String> {
    let volumes = local_volumes()?;
    let gb = |b: u64| round1(b as f64 / 1_000_000_000.0);
    Ok(Value::Array(
        volumes
            .into_iter()
            .map(|(mount, total, free)| {
                let used = total.saturating_sub(free);
                let name = if mount == "/" {
                    "Macintosh HD".to_string()
                } else {
                    mount.rsplit('/').next().unwrap_or(&mount).to_string()
                };
                json!({
                    "mount": mount,
                    "name": name,
                    "total_gb": gb(total),
                    "used_gb": gb(used),
                    "free_gb": gb(free),
                    "percent": if total == 0 { 0.0 } else { round1(used as f64 * 100.0 / total as f64) },
                })
            })
            .collect(),
    ))
}

/// (mount point, total bytes, bytes free for the user) of each local volume the user sees.
#[cfg(target_os = "macos")]
fn local_volumes() -> Result<Vec<(String, u64, u64)>, String> {
    let mut list: *mut libc::statfs = std::ptr::null_mut();
    // SAFETY: getmntinfo points `list` at `n` statfs records it owns; they are read before any other call.
    let n = unsafe { libc::getmntinfo(&mut list, libc::MNT_NOWAIT) };
    if n <= 0 || list.is_null() {
        return Err("cannot list the volumes".to_string());
    }
    // SAFETY: see above.
    let records = unsafe { std::slice::from_raw_parts(list, n as usize) };
    let text = |chars: &[libc::c_char]| {
        let bytes: Vec<u8> = chars.iter().take_while(|&&c| c != 0).map(|&c| c as u8).collect();
        String::from_utf8_lossy(&bytes).into_owned()
    };
    Ok(records
        .iter()
        .filter(|r| r.f_flags & libc::MNT_LOCAL as u32 != 0)
        .map(|r| (text(&r.f_mntonname), text(&r.f_fstypename), r))
        .filter(|(mount, fs, _)| (mount == "/" || mount.starts_with("/Volumes/")) && !matches!(fs.as_str(), "devfs" | "autofs"))
        .map(|(mount, _, r)| {
            let bsize = u64::from(r.f_bsize);
            (mount, r.f_blocks * bsize, r.f_bavail * bsize)
        })
        .collect())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn local_volumes() -> Result<Vec<(String, u64, u64)>, String> {
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: the path is a valid C string and `s` is a writable statvfs.
    if unsafe { libc::statvfs(c"/".as_ptr(), &mut s) } != 0 {
        return Err("cannot read the space of /".to_string());
    }
    let frsize = s.f_frsize as u64;
    Ok(vec![("/".to_string(), s.f_blocks as u64 * frsize, s.f_bavail as u64 * frsize)])
}

#[cfg(not(unix))]
fn local_volumes() -> Result<Vec<(String, u64, u64)>, String> {
    Err("disk readings are available on macOS and Linux only".to_string())
}

/// The GPU's load and memory, from the IOAccelerator statistics (no privilege needed).
pub async fn read_gpu() -> Result<Value, String> {
    if !cfg!(target_os = "macos") {
        return Err("GPU readings are available on macOS only".to_string());
    }
    let out = tokio::process::Command::new("ioreg")
        .args(["-r", "-d", "1", "-w", "0", "-c", "IOAccelerator"])
        .output()
        .await
        .map_err(|e| format!("ioreg: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let number = |key: &str| -> Option<f64> {
        let at = text.find(&format!("\"{key}\"="))? + key.len() + 3;
        let digits: String = text[at..].chars().take_while(|c| c.is_ascii_digit()).collect();
        digits.parse().ok()
    };
    let util = number("Device Utilization %").ok_or("this GPU does not report its load")?;
    let model = text
        .find("\"model\" = \"")
        .map(|i| text[i + 11..].chars().take_while(|&c| c != '"').collect::<String>())
        .unwrap_or_default();
    let cores = text
        .find("\"gpu-core-count\" = ")
        .and_then(|i| text[i + 19..].chars().take_while(char::is_ascii_digit).collect::<String>().parse::<u64>().ok());
    let gb = |b: f64| (b / 1_073_741_824.0 * 100.0).round() / 100.0;
    Ok(json!({
        "model": model,
        "cores": cores,
        "util": util,
        "renderer": number("Renderer Utilization %").unwrap_or(0.0),
        "tiler": number("Tiler Utilization %").unwrap_or(0.0),
        "mem_used_gb": gb(number("In use system memory").unwrap_or(0.0)),
        "mem_alloc_gb": gb(number("Alloc system memory").unwrap_or(0.0)),
    }))
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn reads_cpu_and_memory_of_this_computer() {
        let v = super::read_system_stats().await.unwrap();
        let cpu = v["cpu"].as_f64().unwrap();
        assert!((0.0..=100.0).contains(&cpu), "{v}");
        assert!(v["core_count"].as_u64().unwrap() >= 1);
        let (used, total) = (v["mem_used_gb"].as_f64().unwrap(), v["mem_total_gb"].as_f64().unwrap());
        assert!(total > 0.5 && used > 0.0 && used <= total, "{v}");
    }

    #[tokio::test]
    async fn reads_processes_disks_and_gpu_of_this_computer() {
        let p = super::read_processes().await.unwrap();
        let list = p.as_array().unwrap();
        assert!(!list.is_empty() && list.len() <= 100, "{} processes", list.len());
        assert!(list[0]["name"].as_str().is_some_and(|n| !n.is_empty() && !n.contains('/')));
        assert!(list.windows(2).all(|w| w[0]["mem_mb"].as_f64() >= w[1]["mem_mb"].as_f64()));
        let d = super::read_disks().await.unwrap();
        let root = d.as_array().unwrap().iter().find(|v| v["mount"] == "/").expect("start volume");
        assert!(root["total_gb"].as_f64().unwrap() > 1.0 && root["percent"].as_f64().unwrap() > 0.0, "{root}");
        if cfg!(target_os = "macos") {
            let g = super::read_gpu().await.unwrap();
            assert!((0.0..=100.0).contains(&g["util"].as_f64().unwrap()), "{g}");
            assert!(!g["model"].as_str().unwrap().is_empty(), "{g}");
        }
    }
}
