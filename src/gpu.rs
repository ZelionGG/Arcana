use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gpu {
    pub slot: String,
    pub vendor: String,
    pub device: String,
    pub name: String,
}

pub fn scan_gpus() -> Vec<Gpu> {
    let drm = Path::new("/sys/class/drm");
    let Ok(entries) = std::fs::read_dir(drm) else {
        return Vec::new();
    };
    let mut cards: Vec<_> = entries
        .flatten()
        .filter(|entry| {
            entry.file_name().to_str().is_some_and(|name| {
                name.starts_with("card") && name[4..].chars().all(|ch| ch.is_ascii_digit())
            })
        })
        .collect();
    cards.sort_by_key(|entry| entry.file_name());
    cards
        .into_iter()
        .filter_map(|entry| read_card(&entry.path().join("device")))
        .collect()
}

fn read_card(device: &Path) -> Option<Gpu> {
    let uevent = std::fs::read_to_string(device.join("uevent")).ok()?;
    let slot = uevent
        .lines()
        .find_map(|line| line.strip_prefix("PCI_SLOT_NAME="))?
        .trim()
        .to_string();
    let vendor = std::fs::read_to_string(device.join("vendor"))
        .ok()?
        .trim()
        .trim_start_matches("0x")
        .to_string();
    let id = std::fs::read_to_string(device.join("device"))
        .ok()?
        .trim()
        .trim_start_matches("0x")
        .to_string();
    let name = pci_name(&slot, &vendor);
    Some(Gpu {
        slot,
        vendor,
        device: id,
        name,
    })
}

fn pci_name(slot: &str, vendor: &str) -> String {
    let Ok(output) = Command::new("lspci").args(["-s", slot, "-mm"]).output() else {
        return slot.to_string();
    };
    let text = String::from_utf8_lossy(&output.stdout);
    let parts = split_mm(&text);
    if parts.len() < 4 {
        return slot.to_string();
    }
    let vendor_name = match vendor {
        "10de" => "NVIDIA",
        "1002" => "AMD",
        "8086" => "Intel",
        _ => parts[2].as_str(),
    };
    let model = parts[3]
        .split('[')
        .nth(1)
        .and_then(|rest| rest.split(']').next())
        .unwrap_or(parts[3].as_str());
    format!("{vendor_name} {model}")
}

fn split_mm(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quote = false;
    for ch in line.chars() {
        match ch {
            '"' => quote = !quote,
            ' ' if !quote => {
                if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(ch),
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

pub fn env_for(gpu: &Gpu) -> Vec<(String, String)> {
    let mut env = vec![
        (
            "DRI_PRIME".into(),
            format!("pci-{}", gpu.slot.replace(':', "_").replace('.', "_")),
        ),
        (
            "MESA_VK_DEVICE_SELECT".into(),
            format!("{}:{}", gpu.vendor, gpu.device),
        ),
        (
            "MESA_VK_DEVICE_SELECT_FORCE_DEFAULT_DEVICE".into(),
            "1".into(),
        ),
    ];
    if gpu.vendor == "10de" {
        env.push(("__NV_PRIME_RENDER_OFFLOAD".into(), "1".into()));
        env.push(("__GLX_VENDOR_LIBRARY_NAME".into(), "nvidia".into()));
        env.push(("__VK_LAYER_NV_optimus".into(), "NVIDIA_only".into()));
    } else {
        env.push(("__GLX_VENDOR_LIBRARY_NAME".into(), "mesa".into()));
    }
    env
}

pub fn env_for_slot(slot: &str, gpus: &[Gpu]) -> Vec<(String, String)> {
    gpus.iter()
        .find(|gpu| gpu.slot == slot)
        .map(env_for)
        .unwrap_or_default()
}
