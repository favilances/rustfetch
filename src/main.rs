use sysinfo::{System, Disk, Disks};
use colored::*;
use std::process::Command;
use std::fs;
use std::net::UdpSocket;
use std::path::{Path, PathBuf};
use std::env;
use chrono::Local;

#[derive(Default)]
struct Config {
    use_system_logo: bool,
    logo_file: Option<String>,
    logo_max_height: Option<usize>,
}

fn config_path() -> Option<PathBuf> {
    dirs::config_dir().map(|p| p.join("rustfetch").join("config.toml"))
}

fn get_gpu_info() -> String {
    let output = Command::new("lspci").arg("-mm").output();

    match output {
        Ok(out) if out.status.success() => {
            let output_str = String::from_utf8_lossy(&out.stdout).into_owned();
            let line = output_str
                .lines()
                .find(|l| l.contains("VGA") || l.contains("3D") || l.contains("Display"));

            let parsed_full = line.and_then(|l| {
                // lspci -mm format: "bus" "class" "vendor" "device" ...
                let parts: Vec<&str> = l.split('"').filter(|s| !s.trim().is_empty()).collect();
                let vendor = parts.get(2).map(|s| s.trim()).unwrap_or("");
                let device = parts.get(3).map(|s| s.trim()).unwrap_or("");

                if !vendor.is_empty() && !device.is_empty() {
                    Some(format!("{} {}", vendor, device))
                } else if !device.is_empty() {
                    Some(device.to_string())
                } else if !vendor.is_empty() {
                    Some(vendor.to_string())
                } else {
                    // Fallback: take everything after last ':'
                    let tail = l.rsplit(':').next().map(str::trim).unwrap_or("");
                    if tail.is_empty() { None } else { Some(tail.to_string()) }
                }
            });

            parsed_full.unwrap_or_else(|| "Integrated Graphics".to_string())
        }
        Ok(_) => "N/A (lspci failed)".to_string(),
        Err(_) => "N/A (lspci not available)".to_string(),
    }
}

fn parse_bool(v: &str) -> Option<bool> {
    match v.trim().to_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn ensure_default_config() {
    if let Some(path) = config_path() {
        if path.exists() { return; }
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let default = r#"# rustfetch config
# Sistem logoları kullanılsın mı?
use_system_logo = true

# ascii/ klasöründen özel logo dosyası (örn: "arch2.txt").
# Boş bırakılırsa distro veya varsayılan logo kullanılır.
logo_file = ""

# Logo yüksekliği sınırı (satır). 0 veya boş ise sınırsız.
logo_max_height = 0
"#;
        let _ = fs::write(path, default);
    }
}

fn read_config() -> Config {
    let mut cfg = Config {
        use_system_logo: true,
        logo_file: None,
        logo_max_height: None,
    };

    if let Some(path) = config_path() {
        if let Ok(content) = fs::read_to_string(&path) {
            for line in content.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') { continue; }
                if let Some((k, v)) = line.split_once('=') {
                    let key = k.trim();
                    let val = v.trim().trim_matches('"');
                    match key {
                        "use_system_logo" => {
                            if let Some(b) = parse_bool(val) { cfg.use_system_logo = b; }
                        }
                        "logo_file" => {
                            if !val.is_empty() { cfg.logo_file = Some(val.to_string()); }
                        }
                        "logo_max_height" => {
                            if let Ok(n) = val.parse::<usize>() {
                                if n > 0 {
                                    cfg.logo_max_height = Some(n);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    cfg
}

fn get_os_info() -> (String, String) {
    let mut pretty = "Linux".to_string();
    let mut id = "linux".to_string();

    if let Ok(contents) = fs::read_to_string("/etc/os-release") {
        for line in contents.lines() {
            if line.starts_with("PRETTY_NAME=") {
                pretty = line.replace("PRETTY_NAME=", "").replace('"', "");
            }
            if line.starts_with("ID=") {
                id = line.replace("ID=", "").replace('"', "").to_lowercase();
            }
        }
    }

    (pretty, id)
}

fn get_desktop_env() -> String {
    let vars = [
        "XDG_CURRENT_DESKTOP",
        "DESKTOP_SESSION",
        "GDMSESSION",
        "WAYLAND_DISPLAY",
        "XDG_SESSION_DESKTOP",
    ];

    for key in vars {
        if let Ok(val) = env::var(key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }

    "Bilinmiyor".to_string()
}

fn default_logo() -> Vec<String> {
    vec![
        "    .---.    ".to_string(),
        "   /     \\   ".to_string(),
        "   \\ @ @ /   ".to_string(),
        "   /`---'\\   ".to_string(),
        "  (__/ \\__)  ".to_string(),
        "   -w---w-   ".to_string(),
    ]
}

fn ascii_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();

    if let Ok(env_dir) = env::var("RUSTFETCH_ASCII_DIR") {
        dirs.push(PathBuf::from(env_dir));
    }

    if let Ok(exe) = env::current_exe() {
        if let Some(bin_dir) = exe.parent() {
            dirs.push(bin_dir.join("ascii"));
            if let Some(parent) = bin_dir.parent() {
                dirs.push(parent.join("share/rustfetch/ascii"));
                dirs.push(parent.join("ascii"));
            }
        }
    }

    dirs.push(PathBuf::from("ascii"));
    dirs.push(PathBuf::from("/usr/local/share/rustfetch/ascii"));
    dirs.push(PathBuf::from("/usr/share/rustfetch/ascii"));

    dirs
}

fn load_logo(os_id: &str, cfg: &Config) -> Vec<String> {
    let override_file = env::var("RUSTFETCH_LOGO").ok();
    let mut candidates: Vec<Option<String>> = Vec::new();

    // 0) Env explicit override wins
    candidates.push(override_file);

    // 1) Config-provided explicit file
    if let Some(file) = &cfg.logo_file {
        candidates.push(Some(file.clone()));
    }

    // 2) Distro-specific preferences only if system logo is enabled
    if cfg.use_system_logo {
        if os_id == "arch" {
            candidates.push(Some("arch2.txt".to_string()));
            candidates.push(Some("arch2_small.txt".to_string()));
        }
        candidates.push(Some(format!("{}_small.txt", os_id)));
        candidates.push(Some(format!("{}.txt", os_id)));
        candidates.push(Some("unknown.txt".to_string()));
    }

    // Default height: env override, else config, else shorter Arch logo cap, else unlimited
    let mut max_height = env::var("RUSTFETCH_LOGO_MAX_HEIGHT")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|v| *v > 0)
        .or_else(|| cfg.logo_max_height.filter(|v| *v > 0));
    if max_height.is_none() && cfg.use_system_logo && os_id == "arch" {
        max_height = Some(14);
    }

    let bases = ascii_dirs();

    for file in candidates.into_iter().flatten() {
        for base in &bases {
            let path = base.join(&file);
            if let Ok(content) = fs::read_to_string(&path) {
                let mut lines: Vec<String> = content.lines().map(|s| s.to_string()).collect();
                if let Some(limit) = max_height {
                    lines.truncate(limit);
                }
                if !lines.is_empty() {
                    return lines;
                }
            }
        }
    }

    // If system logo disabled and no custom file, return default cat
    default_logo()
}

fn get_local_ip() -> String {
    UdpSocket::bind("0.0.0.0:0")
        .ok()
        .and_then(|sock| sock.connect("8.8.8.8:80").ok().map(|_| sock))
        .and_then(|sock| sock.local_addr().ok())
        .map(|addr| addr.ip().to_string())
        .unwrap_or_else(|| "N/A".to_string())
}

fn get_public_ip() -> String {
    let cmd = "curl -4 -s https://ifconfig.me || curl -4 -s https://api.ipify.org";
    Command::new("sh")
        .arg("-c")
        .arg(cmd)
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "N/A".to_string())
}

fn get_disk_usage() -> String {
    let disks = Disks::new_with_refreshed_list();
    disks
        .iter()
        .find(|d: &&Disk| d.mount_point() == Path::new("/"))
        .map(|disk: &Disk| {
            let total = disk.total_space();
            let used = disk.total_space().saturating_sub(disk.available_space());
            format!("{} / {}", format_bytes(used), format_bytes(total))
        })
        .unwrap_or_else(|| "N/A".to_string())
}

fn format_uptime(seconds: u64) -> String {
    let days = seconds / 86_400;
    let hours = (seconds % 86_400) / 3_600;
    let minutes = (seconds % 3_600) / 60;

    match (days, hours, minutes) {
        (d, h, m) if d > 0 => format!("{}d {}h {}m", d, h, m),
        (0, h, m) if h > 0 => format!("{}h {}m", h, m),
        _ => format!("{}m", minutes.max(1)),
    }
}

fn format_bytes(bytes: u64) -> String {
    let gib = bytes as f64 / 1024.0_f64.powi(3);
    if gib >= 1.0 {
        format!("{:.1} GiB", gib)
    } else {
        let mib = bytes as f64 / 1024.0_f64.powi(2);
        format!("{:.0} MiB", mib)
    }
}

fn main() {
    let mut sys = System::new_all();
    sys.refresh_memory();
    sys.refresh_cpu();

    ensure_default_config();
    let cfg = read_config();
    let (os_name, os_id) = get_os_info();
    let user = std::env::var("USER").unwrap_or_else(|_| "user".to_string());
    let host = System::host_name().unwrap_or_else(|| "host".to_string());
    let kernel = System::kernel_version().unwrap_or_else(|| "Unknown".to_string());
    let uptime = format_uptime(System::uptime());

    let logical_cores = sys.cpus().len();
    let cpu_name = sys.cpus().first().map(|c| c.brand().trim()).unwrap_or("Unknown CPU");
    let cpu_display = format!("{} ({}t)", cpu_name, logical_cores);
    let ram_total = sys.total_memory();
    let ram_used = sys.used_memory();
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "N/A".to_string());
    let disk = get_disk_usage();
    let local_ip = get_local_ip();
    let public_ip = get_public_ip();
    let time_now = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let desktop = get_desktop_env();

    let logo = load_logo(&os_id, &cfg);

    let info = vec![
        format!("{}@{}", user.green().bold(), host.green().bold()),
        format!("{}", "-----------------------".white()),
        format!("{:<10} {}", "Dağıtım:".cyan().bold(), os_name),
        format!("{:<10} {}", "Çekirdek:".cyan().bold(), kernel),
        format!("{:<10} {}", "Açık Kalma:".cyan().bold(), uptime),
        format!("{:<10} {}", "İşlemci:".cyan().bold(), cpu_display),
        format!("{:<10} {}", "Ekran Kartı:".cyan().bold(), get_gpu_info()),
        format!("{:<10} {} / {}", "Bellek:".cyan().bold(), format_bytes(ram_used), format_bytes(ram_total)),
        format!("{:<10} {}", "Kabuk:".cyan().bold(), shell),
        format!("{:<10} {}", "Masaüstü:".cyan().bold(), desktop),
        format!("{: <10} {}", "Disk:/".cyan().bold(), disk),
        format!("{: <10} {}", "Yerel IP:".cyan().bold(), local_ip),
        format!("{: <10} {}", "Genel IP:".cyan().bold(), public_ip),
        format!("{: <10} {}", "Saat:".cyan().bold(), time_now),
        format!("{: <10} {}", "Rustfetch by:".red(), "Favilances".green().bold()),

    ];

    println!();
    let max_lines = std::cmp::max(logo.len(), info.len());
    let left_width = logo.iter().map(|l| l.chars().count()).max().unwrap_or(0);
    for i in 0..max_lines {
        let raw_left = if i < logo.len() { logo[i].as_str() } else { "" };
        let padded_left = format!("{:width$}", raw_left, width = left_width);
        let colored_left = padded_left.green().bold();
        let r = if i < info.len() { &info[i] } else { "" };
        println!("  {}  {}", colored_left, r);
    }

    print!("\n                ");
    for i in 0..8 {
        print!("{}", "██".color(match i {
            0 => Color::Black, 1 => Color::Red, 2 => Color::Green, 3 => Color::Yellow,
            4 => Color::Blue, 5 => Color::Magenta, 6 => Color::Cyan, _ => Color::White,
        }));
    }
    println!("\n");
}