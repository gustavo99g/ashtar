//! A chave deste computador (ADR 0013): a credencial com que o app entra na API sem senha.
//!
//! [`device_key`] é a única porta. Ela lê o UUID do sistema e o serial da placa-mãe na tabela
//! SMBIOS (`smbios.rs`); se os dois servem, a chave é o hash deles (`key.rs`). Se algum é
//! genérico, ou a tabela não dá para ler, a chave é aleatória: 32 bytes gerados uma vez e
//! guardados no Gerenciador de Credenciais do Windows (`windows.rs`) ou, no Linux, num arquivo do
//! usuário com permissão 600.
//!
//! A mesma placa dá a mesma chave no Windows e no Linux (ADR 0042): num computador com os dois
//! sistemas, a conta é uma só, sem convite de recuperação a cada troca.
//!
//! Regras:
//!
//! - a chave nunca sai do Rust: quem a usa são os comandos `login` e `redeem`
//!   (`commands/identity.rs`), que devolvem ao JavaScript só a sessão;
//! - o log diz o caminho ("hardware" ou "aleatória") e o motivo, nunca os valores;
//! - o nome da credencial leva o identificador do app, então o app de desenvolvimento
//!   (`com.gustavo99g.ashtar.dev`) tem a sua própria chave aleatória.
//!
//! O `marker.rs` guarda a outra metade da identidade, que não é segredo: de quem era a conta
//! deste computador, para a tela "saiu do grupo".

mod key;
pub mod marker;
mod smbios;
#[cfg(target_os = "windows")]
mod windows;

use std::io;
use std::sync::{Mutex, PoisonError};

use tauri::AppHandle;
use tracing::{info, warn};

#[cfg(target_os = "windows")]
use self::windows as platform;

/// No Linux (ADR 0042) a tabela SMBIOS vem do `/sys`, que só o root lê; o pacote do Arch libera a
/// leitura (`packaging/arch/ashtar.tmpfiles`). Sem isso, a chave é a aleatória, guardada num
/// arquivo que só o usuário lê: `~/.local/share/<credencial>` (ou o `$XDG_DATA_HOME`), com
/// permissão 600.
#[cfg(not(target_os = "windows"))]
mod platform {
    use std::io;
    use std::path::{Path, PathBuf};

    pub fn read_smbios() -> io::Result<Vec<u8>> {
        read_smbios_from(Path::new("/sys/firmware/dmi/tables"))
    }

    /// A tabela no formato do Windows (o cabeçalho `RawSMBIOSData` na frente), que o `smbios.rs` lê.
    pub fn read_smbios_from(dir: &Path) -> io::Result<Vec<u8>> {
        let entry = std::fs::read(dir.join("smbios_entry_point"))?;
        let table = std::fs::read(dir.join("DMI"))?;
        // A versão decide a ordem dos bytes do UUID: errada, a chave sairia diferente da do Windows.
        let version = if entry.starts_with(b"_SM3_") {
            entry.get(7..9)
        } else if entry.starts_with(b"_SM_") {
            entry.get(6..8)
        } else {
            None
        };
        let (Some(&[major, minor]), Ok(len)) = (version, u32::try_from(table.len())) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "ponto de entrada da SMBIOS desconhecido",
            ));
        };
        let mut raw = vec![0, major, minor, 0];
        raw.extend(len.to_le_bytes());
        raw.extend(table);
        Ok(raw)
    }

    /// Onde fica a credencial `target` (`com.gustavo99g.ashtar/device-key`).
    fn path_of(target: &str) -> io::Result<PathBuf> {
        let base = std::env::var_os("XDG_DATA_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
            })
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "sem HOME"))?;
        Ok(base.join(target))
    }

    pub fn read_credential(target: &str) -> io::Result<Option<Vec<u8>>> {
        match std::fs::read(path_of(target)?) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub fn write_credential(target: &str, blob: &[u8]) -> io::Result<()> {
        use std::io::Write;
        #[cfg(unix)]
        use std::os::unix::fs::OpenOptionsExt;

        let path = path_of(target)?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = options.open(&path)?;
        file.write_all(blob)?;
        file.sync_all()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum KeyError {
    #[error("Gerenciador de Credenciais: {0}")]
    Credential(io::Error),
    #[error("a credencial guardada tem {0} bytes, e não 32")]
    StoredSize(usize),
    #[error("gerador aleatório do sistema: {0}")]
    Random(getrandom::Error),
}

/// Duas chamadas ao mesmo tempo (o login e um redeem) não podem gerar duas chaves aleatórias.
static RANDOM_KEY: Mutex<()> = Mutex::new(());

/// A chave deste computador: 64 caracteres hexadecimais.
///
/// # Bloqueia
///
/// Lê o firmware e, no caminho aleatório, o Gerenciador de Credenciais: chamar dentro de
/// `spawn_blocking`.
pub fn device_key(app: &AppHandle) -> Result<String, KeyError> {
    let reason = match platform::read_smbios() {
        Ok(raw) => match key::hardware_key(&smbios::parse(&raw)) {
            Ok(key) => {
                info!(caminho = "hardware", "chave do computador");
                return Ok(key);
            }
            Err(generic) => generic.describe(),
        },
        Err(error) => {
            warn!(%error, "não foi possível ler a tabela SMBIOS");
            "tabela SMBIOS ilegível"
        }
    };

    let (key, created) = random_key(&credential_target(app))?;
    info!(
        caminho = "aleatória",
        motivo = reason,
        criada_agora = created,
        "chave do computador"
    );
    Ok(key)
}

/// O nome da credencial no Gerenciador de Credenciais: `com.gustavo99g.ashtar/device-key`.
fn credential_target(app: &AppHandle) -> String {
    format!("{}/device-key", app.config().identifier)
}

/// A chave aleatória guardada, ou uma nova, gravada antes de ser usada. Diz se foi criada agora.
fn random_key(target: &str) -> Result<(String, bool), KeyError> {
    let _guard = RANDOM_KEY.lock().unwrap_or_else(PoisonError::into_inner);

    if let Some(stored) = platform::read_credential(target).map_err(KeyError::Credential)? {
        let bytes: [u8; 32] = stored
            .as_slice()
            .try_into()
            .map_err(|_| KeyError::StoredSize(stored.len()))?;
        return Ok((key::random_key(&bytes), false));
    }

    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(KeyError::Random)?;
    platform::write_credential(target, &bytes).map_err(KeyError::Credential)?;
    Ok((key::random_key(&bytes), true))
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;

    /// Para rodar no seu Windows: `cargo test caminho_da_chave -- --ignored --nocapture`.
    /// Mostra o caminho que este computador segue, sem os valores.
    #[test]
    #[ignore = "lê o firmware deste computador"]
    fn caminho_da_chave_neste_computador() {
        let raw = platform::read_smbios().expect("o Windows deveria entregar a tabela SMBIOS");
        let ids = smbios::parse(&raw);
        println!("SMBIOS {}.{}", raw[1], raw[2]);
        println!(
            "tem uuid: {}; tem serial da placa: {}",
            ids.system_uuid.is_some(),
            ids.board_serial.is_some()
        );
        match key::hardware_key(&ids) {
            Ok(_) => println!("caminho: hardware"),
            Err(generic) => println!("caminho: aleatória ({})", generic.describe()),
        }
    }
}

#[cfg(all(test, not(target_os = "windows")))]
mod linux_tests {
    use super::*;

    /// Um tipo 1 e um tipo 2 mínimos, com o UUID e o serial do exemplo do `key.rs`.
    fn table() -> Vec<u8> {
        let mut table = vec![1, 24, 1, 0, 0, 0, 0, 0];
        table.extend([
            0x78, 0x56, 0x34, 0x12, 0xBC, 0x9A, 0xF0, 0xDE, 0x01, 0x23, 0x89, 0xAB, 0xCD, 0xEF,
            0x01, 0x23,
        ]);
        table.extend([0, 0]);
        table.extend([2, 8, 2, 0, 0, 0, 0, 1]);
        table.extend(b"07C5611_K91E123456\0\0");
        table.extend([127, 4, 3, 0, 0, 0]);
        table
    }

    fn key_with(name: &str, entry: &[u8]) -> io::Result<String> {
        let dir = std::env::temp_dir().join(format!("ashtar-smbios-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join("smbios_entry_point"), entry)?;
        std::fs::write(dir.join("DMI"), table())?;
        let raw = platform::read_smbios_from(&dir);
        std::fs::remove_dir_all(&dir)?;
        Ok(key::hardware_key(&smbios::parse(&raw?)).expect("o exemplo não é genérico"))
    }

    #[test]
    fn a_mesma_placa_da_a_mesma_chave_do_windows() {
        // O valor do `a_chave_do_exemplo_nunca_muda`, que vale para o Windows.
        let windows = "a0bf7b534832551dc8de2a20aa3c75d885f4c2119b5ce826c20b2e1af26828ea";
        // SMBIOS 3 (64 bits): soma, tamanho, versão 3.5. SMBIOS 2 (32 bits): versão 2.8.
        assert_eq!(key_with("v3", b"_SM3_\0\x18\x03\x05\0").unwrap(), windows);
        assert_eq!(key_with("v2", b"_SM_\0\x1f\x02\x08\0").unwrap(), windows);
    }

    #[test]
    fn ponto_de_entrada_desconhecido_e_erro() {
        assert!(key_with("x", b"nada").is_err());
    }
}
