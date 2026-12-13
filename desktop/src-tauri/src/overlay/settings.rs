//! O `overlay.json` (ADR 0039, decisão 21): a chave geral, o jeito dos cartões, as notificações e
//! os jogos e aplicativos onde o overlay já abriu, cada um com a sua chave. Fica no Rust, como o
//! `activity.json`, porque é o Rust que decide mostrar. Um arquivo antigo ou corrompido volta ao
//! padrão; um campo que falta fica no padrão dele.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Quantos jogos e aplicativos a lista guarda (os mais recentes).
const APPS_MAX: usize = 100;

/// O canto do cartão de voz. Embaixo à direita, as notificações sobem por cima dele.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Corner {
    #[default]
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// Um cartão fixado (o alfinete do modo aberto): onde ele fica, em fração do monitor (0 a 1),
/// para valer em qualquer resolução.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CardPlace {
    pub pinned: bool,
    pub x: f64,
    pub y: f64,
}

/// Um jogo ou aplicativo em tela cheia onde o overlay já abriu (ou teria aberto).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OverlayApp {
    /// O caminho do `.exe`, como o Windows deu: a chave da lista (sem diferença de maiúsculas).
    pub exe: String,
    pub name: String,
    /// Reconhecido como jogo (ADR 0033); falso, é um aplicativo que cobriu o monitor.
    pub game: bool,
    /// A chave da lista: desligada, o overlay não aparece nele ("útil com anticheat").
    pub enabled: bool,
    /// Da última vez, rodava em tela cheia exclusiva: o overlay não tem como aparecer.
    pub exclusive: bool,
    /// A última vez que ficou em primeiro plano, em milissegundos desde 1970.
    pub last_seen: i64,
}

/// O que as Configurações › Overlay mudam. A lista dos jogos fica fora: ela muda pelo
/// [`OverlaySettings::set_app_enabled`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OverlayPrefs {
    /// A chave geral. Desligada, a janela não aparece em lugar nenhum.
    pub enabled: bool,
    /// Também nos aplicativos em tela cheia (um vídeo, um filme), não só nos jogos.
    pub fullscreen_apps: bool,
    pub corner: Corner,
    /// No cartão de voz, só quem está falando (e você).
    pub only_speaking: bool,
    /// A opacidade do fundo dos cartões, de 0 a 100.
    pub opacity: u8,
    /// "Você está mudo" ao falar mutado.
    pub muted_warning: bool,
    /// As notificações aparecem no overlay.
    pub notifications: bool,
    /// Só menções e conversas privadas; desligado, também "começou a transmitir".
    pub mentions_only: bool,
    /// O começo da mensagem no cartão; desligado, só quem mandou e onde.
    pub show_text: bool,
    /// Os cartões fixados, pelo nome do cartão (`voice`, `share`).
    pub cards: BTreeMap<String, CardPlace>,
}

impl Default for OverlayPrefs {
    fn default() -> Self {
        Self {
            enabled: true,
            fullscreen_apps: true,
            corner: Corner::TopLeft,
            only_speaking: false,
            opacity: 40,
            muted_warning: true,
            notifications: true,
            mentions_only: true,
            show_text: false,
            cards: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OverlaySettings {
    #[serde(flatten)]
    pub prefs: OverlayPrefs,
    /// Do mais recente para o mais antigo.
    pub apps: Vec<OverlayApp>,
}

impl OverlaySettings {
    /// Lê o arquivo; sem ele, ou corrompido, o padrão.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Grava por um arquivo temporário, como o `activity.json`.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let partial = path.with_extension("json.part");
        std::fs::write(&partial, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&partial, path)
    }

    /// Troca as preferências; a opacidade fica entre 0 e 100.
    pub fn set_prefs(&mut self, mut prefs: OverlayPrefs) {
        prefs.opacity = prefs.opacity.min(100);
        self.prefs = prefs;
    }

    fn find(&self, exe: &str) -> Option<usize> {
        self.apps
            .iter()
            .position(|app| app.exe.eq_ignore_ascii_case(exe))
    }

    /// Se o overlay pode aparecer em `exe`: desligado na lista, não.
    pub fn allows(&self, exe: &str) -> bool {
        self.find(exe).is_none_or(|i| self.apps[i].enabled)
    }

    /// Anota que `exe` ficou em primeiro plano com o overlay possível: vai para o topo da lista,
    /// com a chave que já tinha (ligada, se é novo). Devolve se a lista mudou além da hora (para
    /// gravar só quando vale).
    pub fn saw(&mut self, exe: &str, name: &str, game: bool, exclusive: bool, now: i64) -> bool {
        let (mut app, changed) = match self.find(exe) {
            Some(i) => {
                let app = self.apps.remove(i);
                let changed =
                    i != 0 || app.name != name || app.game != game || app.exclusive != exclusive;
                (app, changed)
            }
            None => (
                OverlayApp {
                    exe: exe.to_owned(),
                    name: name.to_owned(),
                    game,
                    enabled: true,
                    exclusive,
                    last_seen: now,
                },
                true,
            ),
        };
        name.clone_into(&mut app.name);
        app.game = game;
        app.exclusive = exclusive;
        app.last_seen = now;
        self.apps.insert(0, app);
        self.apps.truncate(APPS_MAX);
        changed
    }

    /// Liga ou desliga o overlay num jogo da lista. Devolve se ele estava na lista.
    pub fn set_app_enabled(&mut self, exe: &str, enabled: bool) -> bool {
        match self.find(exe) {
            Some(i) => {
                self.apps[i].enabled = enabled;
                true
            }
            None => false,
        }
    }

    /// Tira um jogo da lista (volta a ser novo, com a chave ligada).
    pub fn forget_app(&mut self, exe: &str) {
        self.apps.retain(|app| !app.exe.eq_ignore_ascii_case(exe));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sem_arquivo_ou_corrompido_vale_o_padrao() {
        let dir = std::env::temp_dir().join(format!("ashtar-overlay-{}", std::process::id()));
        let path = dir.join("overlay.json");
        assert_eq!(OverlaySettings::load(&path), OverlaySettings::default());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, "{ não é json").unwrap();
        assert_eq!(OverlaySettings::load(&path), OverlaySettings::default());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn o_padrao_e_o_do_quadro() {
        let prefs = OverlayPrefs::default();
        assert!(prefs.enabled);
        assert!(prefs.fullscreen_apps);
        assert_eq!(prefs.corner, Corner::TopLeft);
        assert_eq!(prefs.opacity, 40);
        assert!(prefs.muted_warning);
        assert!(prefs.notifications && prefs.mentions_only && !prefs.show_text);
    }

    #[test]
    fn campo_que_falta_fica_no_padrao() {
        let settings: OverlaySettings =
            serde_json::from_str(r#"{ "enabled": false, "corner": "topRight" }"#).unwrap();
        assert!(!settings.prefs.enabled);
        assert_eq!(settings.prefs.corner, Corner::TopRight);
        assert_eq!(settings.prefs.opacity, 40);
        assert!(settings.apps.is_empty());
    }

    #[test]
    fn grava_e_le_de_volta() {
        let dir = std::env::temp_dir().join(format!("ashtar-overlay-rw-{}", std::process::id()));
        let path = dir.join("overlay.json");
        let mut settings = OverlaySettings::default();
        settings.prefs.only_speaking = true;
        settings.prefs.cards.insert(
            "voice".into(),
            CardPlace {
                pinned: true,
                x: 0.1,
                y: 0.2,
            },
        );
        settings.saw(r"C:\Jogos\cs2.exe", "Counter-Strike 2", true, false, 10);
        settings.save(&path).unwrap();
        assert_eq!(OverlaySettings::load(&path), settings);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn o_visto_vai_para_o_topo_e_guarda_a_chave() {
        let mut settings = OverlaySettings::default();
        assert!(settings.saw(r"C:\a.exe", "A", true, false, 1));
        assert!(settings.saw(r"C:\b.exe", "B", false, false, 2));
        assert!(settings.set_app_enabled(r"c:\A.EXE", false));
        assert!(!settings.allows(r"C:\a.exe"));
        // Volta ao topo sem ligar de novo.
        assert!(settings.saw(r"C:\a.exe", "A", true, false, 3));
        assert_eq!(settings.apps[0].exe, r"C:\a.exe");
        assert!(!settings.apps[0].enabled);
        assert_eq!(settings.apps[0].last_seen, 3);
        // Só a hora mudou: não precisa gravar.
        assert!(!settings.saw(r"C:\a.exe", "A", true, false, 4));
        // Passou a rodar em tela cheia exclusiva: muda.
        assert!(settings.saw(r"C:\a.exe", "A", true, true, 5));
        assert!(settings.allows(r"C:\nunca-visto.exe"));
        assert!(!settings.set_app_enabled(r"C:\nunca-visto.exe", false));
    }

    #[test]
    fn a_lista_tem_tamanho_maximo_e_a_opacidade_tem_teto() {
        let mut settings = OverlaySettings::default();
        for i in 0..(APPS_MAX + 5) {
            settings.saw(&format!(r"C:\{i}.exe"), "x", false, false, i as i64);
        }
        assert_eq!(settings.apps.len(), APPS_MAX);
        settings.set_prefs(OverlayPrefs {
            opacity: 250,
            ..OverlayPrefs::default()
        });
        assert_eq!(settings.prefs.opacity, 100);
        settings.forget_app(&format!(r"C:\{}.exe", APPS_MAX + 4));
        assert_eq!(settings.apps.len(), APPS_MAX - 1);
    }
}
