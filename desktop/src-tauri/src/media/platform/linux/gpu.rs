//! O nome da placa de vídeo, para o painel da transmissão e o "Enviar logs".

use std::path::Path;

/// As listas de nomes do PCI, no Arch e no Debian.
const PCI_IDS: [&str; 2] = ["/usr/share/hwdata/pci.ids", "/usr/share/misc/pci.ids"];

/// A placa do primeiro `card*` do sistema; sem a lista de nomes, os números dela.
pub fn gpu_name() -> Option<String> {
    let mut cards: Vec<_> = std::fs::read_dir("/sys/class/drm")
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_prefix("card"))
                .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
        })
        .collect();
    cards.sort();
    // A placa dedicada vem antes da integrada: é a que tem mais memória própria.
    let card = cards.into_iter().max_by_key(|card| vram(card))?;
    let vendor = hex_id(&card.join("device/vendor"))?;
    let device = hex_id(&card.join("device/device"))?;
    let name = PCI_IDS
        .iter()
        .find_map(|path| std::fs::read(path).ok())
        .and_then(|list| find_name(&String::from_utf8_lossy(&list), &vendor, &device));
    Some(name.unwrap_or_else(|| format!("{vendor}:{device}")))
}

fn vram(card: &Path) -> u64 {
    std::fs::read_to_string(card.join("device/mem_info_vram_total"))
        .ok()
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or(0)
}

fn hex_id(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    Some(text.trim().trim_start_matches("0x").to_ascii_lowercase())
}

/// O nome do modelo no formato do `pci.ids`: o fabricante sem recuo, os modelos com um tab. O nome
/// comercial vem entre colchetes quando há.
fn find_name(list: &str, vendor: &str, device: &str) -> Option<String> {
    let mut inside = false;
    for line in list.lines() {
        if let Some(model) = line.strip_prefix('\t') {
            if !inside || model.starts_with('\t') {
                continue;
            }
            if let Some(name) = model.strip_prefix(device) {
                let name = name.trim();
                let commercial = name
                    .split_once('[')
                    .and_then(|(_, rest)| rest.split_once(']'))
                    .map(|(inner, _)| inner);
                return Some(commercial.unwrap_or(name).to_owned());
            }
        } else if !line.starts_with('#') {
            inside = line.starts_with(vendor);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "# pci\n1002  Advanced Micro Devices, Inc. [AMD/ATI]\n\
        \t7480  Navi 33 [Radeon RX 7600]\n\
        \t7550  Navi 48 [Radeon RX 9070/9070 XT/9070 GRE]\n\
        \t\t1002 0001  Outra\n\
        10de  NVIDIA Corporation\n\t7550  Placa qualquer\n";

    #[test]
    fn o_nome_vem_do_fabricante_certo() {
        assert_eq!(
            find_name(LIST, "1002", "7550").as_deref(),
            Some("Radeon RX 9070/9070 XT/9070 GRE")
        );
        assert_eq!(
            find_name(LIST, "10de", "7550").as_deref(),
            Some("Placa qualquer")
        );
        assert_eq!(find_name(LIST, "8086", "7550"), None);
    }
}
