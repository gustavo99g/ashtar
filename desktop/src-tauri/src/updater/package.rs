//! A atualização no Linux: o pacote do Arch (ADR 0044).
//!
//! O app baixa o pacote do release, com a assinatura ao lado, para a pasta de cache. Instalar é do
//! `pacman`, que precisa do administrador: o app chama a si mesmo pelo `pkexec`, que abre a janela
//! da senha do sistema. Essa segunda execução ([`run_installer`]) roda como root e não confia em
//! nada do que recebeu: copia o pacote para uma pasta em que só o root escreve, confere a
//! assinatura ali e só então chama o `pacman`. Assim ninguém troca o arquivo no meio do caminho.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Mutex;
use std::time::Duration;

use base64::Engine;
use minisign_verify::{PublicKey, Signature};
use tauri::{AppHandle, Manager};
use tauri_plugin_updater::Error;

use super::{endpoint, AutoUpdate};

/// Onde o pacote instala o app. O `packaging/arch/ashtar.policy` cita o mesmo caminho.
const INSTALLED_EXE: &str = "/usr/bin/ashtar";
/// O argumento da execução como root. Também está no `ashtar.policy`.
const INSTALL_ARG: &str = "--install-package";
/// A pasta dos pacotes do `pacman`, em que só o root escreve.
const ROOT_DIR: &str = "/var/cache/pacman/pkg";
/// Um pacote tem umas dezenas de MB; além disto, algo está errado.
const MAX_PACKAGE_BYTES: u64 = 500 * 1024 * 1024;

/// As saídas do [`run_installer`]. Longe de 1 (o `pacman`) e de 126/127 (o `pkexec`).
const EXIT_REJECTED: i32 = 10;
const EXIT_ALREADY_INSTALLED: i32 = 11;

/// Um pacote baixado e com a assinatura conferida.
#[derive(Debug, Clone)]
pub struct ReadyPackage {
    version: String,
    path: PathBuf,
}

impl ReadyPackage {
    pub fn version(&self) -> &str {
        &self.version
    }
}

/// Se este processo é o app instalado pelo pacote. Depois de uma troca do pacote com o app aberto,
/// o `/proc/self/exe` ganha um " (deleted)".
pub fn installed() -> bool {
    std::env::current_exe()
        .is_ok_and(|exe| exe.to_string_lossy().trim_end_matches(" (deleted)") == INSTALLED_EXE)
}

fn package_name(version: &str) -> String {
    format!("ashtar-{version}-1-x86_64.pkg.tar.zst")
}

/// Não é `.sig`: esse nome é o da assinatura GPG, que o `pacman` tentaria ler.
fn signature_path(package: &Path) -> PathBuf {
    let mut path = package.as_os_str().to_owned();
    path.push(".minisig");
    path.into()
}

/// Só números e pontos: a versão entra no nome do arquivo e no endereço.
fn is_newer(candidate: &str, current: &str) -> bool {
    let parse = |version: &str| -> Option<Vec<u32>> {
        let parts: Vec<u32> = version
            .split('.')
            .map(str::parse)
            .collect::<Result<_, _>>()
            .ok()?;
        (parts.len() == 3).then_some(parts)
    };
    matches!((parse(candidate), parse(current)), (Some(new), Some(old)) if new > old)
}

/// A chave pública do updater, a mesma do Windows.
fn public_key() -> String {
    let config: serde_json::Value =
        serde_json::from_str(include_str!("../../tauri.conf.json")).expect("tauri.conf.json");
    config["plugins"]["updater"]["pubkey"]
        .as_str()
        .expect("a chave do updater")
        .to_owned()
}

/// A versão deste programa, sem depender do Tauri (o [`run_installer`] roda sem ele).
fn own_version() -> String {
    let package: serde_json::Value =
        serde_json::from_str(include_str!("../../../package.json")).expect("package.json");
    package["version"].as_str().expect("a versão").to_owned()
}

fn decode_base64(text: &str) -> Result<String, Error> {
    let invalid = || Error::SignatureUtf8(text.chars().take(40).collect());
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(text.trim())
        .map_err(|_| invalid())?;
    String::from_utf8(bytes).map_err(|_| invalid())
}

/// Confere a assinatura e devolve a versão que ela diz. Nome e versão vêm do comentário assinado,
/// não do nome do arquivo: um pacote antigo, mesmo verdadeiro, não passa por novo.
fn verify(package: &[u8], signature: &str, public_key: &str) -> Result<String, Error> {
    let public_key = PublicKey::decode(&decode_base64(public_key)?)?;
    let signature = Signature::decode(&decode_base64(signature)?)?;
    public_key.verify(package, &signature, true)?;

    // Só depois de conferir: é a assinatura que garante o comentário.
    let field = |name: &str| {
        signature
            .trusted_comment()
            .split('\t')
            .find_map(|field| field.strip_prefix(name))
    };
    let version = field("version:").ok_or(Error::MissingSignedVersion)?;
    if field("file:") != Some(package_name(version).as_str()) {
        return Err(Error::MissingSignedVersion);
    }
    Ok(version.to_owned())
}

async fn get(url: &str) -> Result<reqwest::Response, reqwest::Error> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(30))
        .build()?
        .get(url)
        .send()
        .await?
        .error_for_status()
}

/// Como [`get`], com `None` no lugar do 404.
async fn get_existing(url: &str) -> Result<Option<reqwest::Response>, reqwest::Error> {
    match get(url).await {
        Ok(response) => Ok(Some(response)),
        Err(error) if error.status() == Some(reqwest::StatusCode::NOT_FOUND) => Ok(None),
        Err(error) => Err(error),
    }
}

impl AutoUpdate {
    /// Devolve a versão baixada agora, ou `None` se não havia nada novo.
    pub(super) async fn check_and_download(
        &self,
        app: &AppHandle,
    ) -> Result<Option<String>, Error> {
        #[derive(serde::Deserialize)]
        struct Manifest {
            version: String,
        }
        let channel = self.current_channel();
        let manifest: Manifest = get(endpoint(channel)).await?.json().await?;
        let version = manifest.version;
        let dir = app.path().app_cache_dir()?.join("updates");
        if !is_newer(&version, &app.package_info().version.to_string()) {
            tracing::debug!(?channel, "nenhuma versão nova");
            // O pacote da atualização passada já foi instalado.
            let _ = tokio::fs::remove_dir_all(&dir).await;
            return Ok(None);
        }
        if self.pending_version().as_deref() == Some(version.as_str()) {
            return Ok(None);
        }

        let path = dir.join(package_name(&version));
        if !downloaded(&path, &version).await {
            let url = format!(
                "https://github.com/gustavo99g/ashtar-releases/releases/download/v{version}/{}",
                package_name(&version)
            );
            // O pacote do Arch sai uns minutos depois do instalador do Windows, que é quem troca o
            // manifesto: até lá, é como se não houvesse versão nova.
            let Some(signature) = get_existing(&format!("{url}.minisig")).await? else {
                tracing::info!(%version, "a versão nova ainda não tem o pacote do Arch");
                return Ok(None);
            };
            let signature = signature.text().await?;
            let Some(package) = get_existing(&url).await? else {
                return Ok(None);
            };
            tracing::info!(%version, ?channel, "baixando atualização");
            let package = package.bytes().await?;
            check_version(&package, &signature, &version)?;

            // Uma versão pulada não fica ocupando espaço.
            let _ = tokio::fs::remove_dir_all(&dir).await;
            tokio::fs::create_dir_all(&dir).await?;
            tokio::fs::write(&path, &package).await?;
            tokio::fs::write(signature_path(&path), signature).await?;
        }

        *self.lock() = Some(ReadyPackage {
            version: version.clone(),
            path,
        });
        tracing::info!(%version, "atualização pronta");
        Ok(Some(version))
    }

    /// Pede a senha do computador e instala o pacote baixado. `Ok(true)`: falta reabrir o app.
    /// `Ok(false)` se não havia nada baixado. O erro já é o texto para a pessoa.
    ///
    /// # Bloqueia
    ///
    /// Até a pessoa responder à janela da senha e o `pacman` terminar.
    pub fn install_now(&self) -> Result<bool, String> {
        // O botão está em dois lugares, e cada clique abriria outra janela de senha.
        static INSTALLING: Mutex<()> = Mutex::new(());
        let Ok(_guard) = INSTALLING.try_lock() else {
            return Err("A instalação já começou. Procure a janela da senha.".into());
        };
        let Some(ready) = self.lock().clone() else {
            return Ok(false);
        };

        tracing::info!(version = %ready.version, "pedindo a senha para instalar a atualização");
        // Sem a janela da senha no sistema, o `pkexec` perguntaria num terminal que ninguém vê.
        let result = Command::new("pkexec")
            .arg("--disable-internal-agent")
            .args([INSTALLED_EXE, INSTALL_ARG])
            .arg(&ready.path)
            .output();
        match &result {
            Ok(output) => tracing::info!(
                status = %output.status,
                saida = %String::from_utf8_lossy(&output.stdout),
                erros = %String::from_utf8_lossy(&output.stderr),
                "o instalador terminou"
            ),
            Err(error) => tracing::error!(%error, "não foi possível chamar o pkexec"),
        }
        match failure(result, &install_command(&ready.path)) {
            None => Ok(true),
            Some(message) => Err(message),
        }
    }

    /// No Linux, nada é instalado ao fechar: a janela da senha apareceria sem a pessoa pedir.
    pub fn install_on_exit(&self) {}

    /// O comando do terminal para a versão baixada.
    pub fn install_command(&self) -> Option<String> {
        self.lock()
            .as_ref()
            .map(|ready| install_command(&ready.path))
    }
}

fn check_version(package: &[u8], signature: &str, version: &str) -> Result<(), Error> {
    if verify(package, signature, &public_key())? != version {
        return Err(Error::MissingSignedVersion);
    }
    Ok(())
}

/// Se o pacote já está inteiro na pasta, de uma abertura anterior.
async fn downloaded(path: &Path, version: &str) -> bool {
    let (Ok(package), Ok(signature)) = (
        tokio::fs::read(path).await,
        tokio::fs::read_to_string(signature_path(path)).await,
    ) else {
        return false;
    };
    check_version(&package, &signature, version).is_ok()
}

fn install_command(path: &Path) -> String {
    let path = path.to_string_lossy().replace('\'', r"'\''");
    format!("sudo pacman -U '{path}'")
}

/// O que dizer à pessoa, ou `None` se instalou.
fn failure(result: std::io::Result<Output>, command: &str) -> Option<String> {
    let by_terminal = |reason: &str| Some(format!("{reason} Instale pelo terminal: {command}"));
    let Ok(output) = result else {
        return by_terminal("Falta o pacote polkit, que pede a senha.");
    };
    let stderr = String::from_utf8_lossy(&output.stderr);
    match output.status.code() {
        // Já instalada (pelo terminal, com o app aberto): só falta reabrir.
        Some(0 | EXIT_ALREADY_INSTALLED) => None,
        Some(126) => Some(
            "A senha não foi confirmada. Para tentar de novo, abra Configurações › Aplicativo."
                .into(),
        ),
        Some(127) if stderr.contains("No authentication agent") => {
            by_terminal("O sistema não tem uma janela para pedir a senha.")
        }
        // Senha errada demais, ou alguém que não é administrador.
        Some(127) => Some(
            "O sistema não aceitou a senha. Tente de novo em Configurações › Aplicativo.".into(),
        ),
        Some(EXIT_REJECTED) => Some("A assinatura do pacote não confere.".into()),
        _ if stderr.contains("unable to lock database") => {
            Some("O pacman está ocupado com outra instalação. Tente de novo quando acabar.".into())
        }
        _ => by_terminal("O pacman não conseguiu instalar."),
    }
}

/// A execução como root, se foi essa a pedida: a saída do processo. Roda antes de tudo no `main`,
/// sem log nem janela; o que ela escreve vai para o log do app que a chamou.
pub fn run_installer(mut args: impl Iterator<Item = std::ffi::OsString>) -> Option<i32> {
    if args.nth(1)? != INSTALL_ARG {
        return None;
    }
    let Some(path) = args.next().map(PathBuf::from) else {
        eprintln!("falta o caminho do pacote");
        return Some(EXIT_REJECTED);
    };
    Some(install_as_root(&path).unwrap_or_else(|error| {
        eprintln!("{error}");
        1
    }))
}

fn install_as_root(path: &Path) -> std::io::Result<i32> {
    let read = |path: &Path| -> std::io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        std::fs::File::open(path)?
            .take(MAX_PACKAGE_BYTES)
            .read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    // O que foi conferido é o que está na memória, e é dela que sai a cópia instalada.
    let package = read(path)?;
    let signature = read(&signature_path(path))?;
    let version = match verify(
        &package,
        &String::from_utf8_lossy(&signature),
        &public_key(),
    ) {
        Ok(version) => version,
        Err(error) => {
            eprintln!("pacote recusado: {error}");
            return Ok(EXIT_REJECTED);
        }
    };
    if !is_newer(&version, &own_version()) {
        eprintln!("a versão {version} não é mais nova que a instalada");
        return Ok(EXIT_ALREADY_INSTALLED);
    }

    std::fs::create_dir_all(ROOT_DIR)?;
    let copy = Path::new(ROOT_DIR).join(package_name(&version));
    let status = std::fs::write(&copy, &package).and_then(|()| {
        Command::new("/usr/bin/pacman")
            .args(["-U", "--noconfirm"])
            .arg(&copy)
            .env_clear()
            .env("PATH", "/usr/bin")
            .env("HOME", "/root")
            .env("LC_ALL", "C")
            .status()
    });
    let _ = std::fs::remove_file(&copy);
    Ok(if status?.success() { 0 } else { 1 })
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::ExitStatusExt;

    use super::*;

    // Uma chave só dos testes, e `oi\n` assinado como o pacote da 1.2.2 (`tauri signer sign`).
    const TEST_KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IEM1RTIwQzBENkZBMzg3NTEKUldSUmg2TnZEUXppeFhoTHlnVzhuUGpjNXM1ZHM4cUlRTVEzZjJJdUFlOHBVSW1iVWdYZFJnWU4K";
    const TEST_SIGNATURE: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVSUmg2TnZEUXppeFZwRnJDL1ZsWnBHdlZOSkFLV1lVZUZ1V2tUUlJRUUl6ajNWbkxLY21hYXAwRjFqUGhSU1FVak1VK2JXUTVzczVjWVI5c1dFZ2hzdFd0TkdhOXdmclFVPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk4ODM5NDY4CWZpbGU6YXNodGFyLTEuMi4yLTEteDg2XzY0LnBrZy50YXIuenN0CXZlcnNpb246MS4yLjIKbjc0aVlkL0pQeVBUTDdnWThHQ043eTRzV00zdnF2SHluWnNhK092Ykp0UllzRG1nQmlPcTd6bTROaXAwTEhJSDJIeUVvYnZuV0NUa0lWenp2SkUyRFE9PQo=";
    // O mesmo conteúdo, assinado com outro nome de arquivo.
    const OTHER_FILE_SIGNATURE: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVSUmg2TnZEUXppeFJMQllib1I4SmlvQ0RraERHK2tSeEltaHF6K04vbWpaTkg4V29BRGlTRVBiNW1GNzJCNGpwVDhNZTNuQVNIWnduTTY1dkVlSTBodGwzUVJaS0d3blEwPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk4ODM5NDY4CWZpbGU6QXNodGFyXzEuMi4yX3g2NC1zZXR1cC5leGUJdmVyc2lvbjoxLjIuMgpiNGdBMkxzbXIxVFpuQlcvMlZ0UWU1MHRCMUZVWXBPM0s4T2MydEk5VE12cXN1STlzMFpKcjA3Yy9uR0M1M1BhSVg5MThDVHd0VHkvZVFRMytyWE1CQT09Cg==";

    #[test]
    fn a_versao_nova_do_pacote() {
        assert!(is_newer("1.10.0", "1.9.3"));
        assert!(!is_newer("1.2.0", "1.2.0"));
        assert!(!is_newer("1.1.9", "1.2.0"));
        assert!(!is_newer("9.9.9; rm -rf", "1.2.0"));
        assert!(!is_newer("../9.9.9", "1.2.0"));
    }

    #[test]
    fn so_passa_o_pacote_assinado_com_a_chave_certa() {
        assert_eq!(verify(b"oi\n", TEST_SIGNATURE, TEST_KEY).unwrap(), "1.2.2");
        assert!(verify(b"outro\n", TEST_SIGNATURE, TEST_KEY).is_err());
        assert!(verify(b"oi\n", TEST_SIGNATURE, &public_key()).is_err());
        assert!(verify(b"oi\n", "lixo", TEST_KEY).is_err());
        assert!(verify(b"oi\n", OTHER_FILE_SIGNATURE, TEST_KEY).is_err());
    }

    #[test]
    fn a_chave_e_a_versao_do_app_sao_legiveis() {
        assert!(PublicKey::decode(&decode_base64(&public_key()).unwrap()).is_ok());
        assert!(is_newer(&own_version(), "0.0.1"));
    }

    #[test]
    fn cada_saida_tem_o_seu_recado() {
        let exit = |code: i32, stderr: &str| {
            failure(
                Ok(Output {
                    status: std::process::ExitStatus::from_raw(code << 8),
                    stdout: vec![],
                    stderr: stderr.into(),
                }),
                "COMANDO",
            )
        };
        assert_eq!(exit(0, ""), None);
        assert_eq!(exit(EXIT_ALREADY_INSTALLED, ""), None);
        assert!(!exit(126, "").unwrap().contains("COMANDO"));
        assert!(exit(127, "Not authorized").unwrap().contains("senha"));
        assert!(exit(127, "…: No authentication agent found.")
            .unwrap()
            .contains("COMANDO"));
        assert!(exit(1, "error: unable to lock database")
            .unwrap()
            .contains("ocupado"));
        assert!(exit(1, "").unwrap().contains("COMANDO"));
    }

    #[test]
    fn so_o_argumento_certo_vira_instalador() {
        let run = |args: &[&str]| {
            run_installer(
                args.iter()
                    .map(std::ffi::OsString::from)
                    .collect::<Vec<_>>()
                    .into_iter(),
            )
        };
        assert_eq!(run(&["ashtar"]), None);
        assert_eq!(run(&["ashtar", "--tray"]), None);
        assert_eq!(run(&["ashtar", INSTALL_ARG]), Some(EXIT_REJECTED));
        assert_eq!(run(&["ashtar", INSTALL_ARG, "/nao/existe"]), Some(1));
    }

    #[test]
    fn o_comando_do_terminal_aguenta_qualquer_pasta() {
        assert_eq!(
            install_command(Path::new("/home/d'arc/a b.zst")),
            r"sudo pacman -U '/home/d'\''arc/a b.zst'"
        );
    }
}
