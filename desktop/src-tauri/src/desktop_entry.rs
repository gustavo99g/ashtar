//! Quem o Ashtar é para o sistema, no Linux (ADR 0042).
//!
//! O portal guarda as permissões (os atalhos aprovados, a fonte da transmissão) pelo id do
//! aplicativo, e só aceita um id que tenha um arquivo `.desktop`. O pacote instala o dele; quem
//! roda pelo código (`pnpm app:dev`) não tem, e o app grava um na pasta da pessoa. Quando o pacote
//! aparece, o arquivo gravado sai, para não esconder o do pacote no menu.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use tauri::AppHandle;
use tokio::sync::OnceCell;

/// A linha que diz que o arquivo é nosso, e pode ser regravado ou apagado.
const MARK: &str = "X-Ashtar-Generated=true";

static APP_ID: OnceLock<String> = OnceLock::new();
static REGISTERED: OnceCell<()> = OnceCell::const_new();

/// Deixa o arquivo `.desktop` em ordem. Chamado uma vez, ao abrir.
pub fn prepare(app: &AppHandle) {
    let id = app.config().identifier.clone();
    if let Err(error) = write_entry(&id) {
        tracing::warn!(%error, "não foi possível gravar o arquivo .desktop do app");
    }
    let _ = APP_ID.set(id);
}

/// Diz ao portal quem é o app, uma vez, antes do primeiro pedido. Falhar não impede nada: um
/// portal antigo não tem o registro, e o pedido segue sem nome.
pub async fn register_portal() {
    REGISTERED
        .get_or_init(|| async {
            let Some(id) = APP_ID.get() else { return };
            let result = match ashpd::AppID::try_from(id.as_str()) {
                Ok(id) => ashpd::register_host_app(id)
                    .await
                    .map_err(|error| error.to_string()),
                Err(error) => Err(error.to_string()),
            };
            match result {
                Ok(()) => tracing::info!(%id, "app registrado no portal"),
                Err(error) => tracing::warn!(%error, "o portal não registrou o app"),
            }
        })
        .await;
}

fn write_entry(id: &str) -> std::io::Result<()> {
    let name = format!("{id}.desktop");
    let own = user_data_dir().map(|dir| dir.join("applications").join(&name));
    let Some(own) = own else { return Ok(()) };
    let ours = std::fs::read_to_string(&own).is_ok_and(|text| text.contains(MARK));
    if system_data_dirs()
        .iter()
        .any(|dir| dir.join("applications").join(&name).exists())
    {
        if ours {
            std::fs::remove_file(&own)?;
        }
        return Ok(());
    }
    if own.exists() && !ours {
        return Ok(());
    }
    let text = entry(&std::env::current_exe()?);
    if std::fs::read_to_string(&own).is_ok_and(|current| current == text) {
        return Ok(());
    }
    if let Some(parent) = own.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&own, text)
}

fn entry(exe: &Path) -> String {
    // Aspas e barras têm de ser escapadas dentro das aspas do `Exec`.
    let exe = exe
        .to_string_lossy()
        .replace('\\', "\\\\\\\\")
        .replace('"', "\\\\\"")
        .replace('%', "%%");
    format!(
        "[Desktop Entry]\nType=Application\nName=Ashtar\nExec=\"{exe}\"\nIcon=ashtar\n\
         Categories=Network;Chat;\nNoDisplay=true\n{MARK}\n"
    )
}

fn user_data_dir() -> Option<PathBuf> {
    absolute(std::env::var_os("XDG_DATA_HOME"))
        .or_else(|| absolute(std::env::var_os("HOME")).map(|home| home.join(".local/share")))
}

fn system_data_dirs() -> Vec<PathBuf> {
    std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|dirs| !dirs.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into())
        .split(':')
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .collect()
}

fn absolute(value: Option<std::ffi::OsString>) -> Option<PathBuf> {
    value.map(PathBuf::from).filter(|path| path.is_absolute())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn o_exec_vai_entre_aspas_e_o_arquivo_e_marcado_como_nosso() {
        let text = entry(Path::new("/home/kid/meus projetos/ashtar 100%"));
        assert!(text.contains("Exec=\"/home/kid/meus projetos/ashtar 100%%\"\n"));
        assert!(text.contains(MARK));
    }
}
