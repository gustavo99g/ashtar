//! Quando o overlay aparece (ADR 0039, decisões 11 e 12), em lógica pura: recebe o que o Windows
//! disse da janela em primeiro plano e devolve o veredito. A conversa com o Windows fica em
//! `windows.rs`, e o efeito (mostrar, esconder, gravar) em `mod.rs`.

use super::settings::OverlaySettings;

/// Um retângulo em pixels físicos da área de trabalho virtual (`right` e `bottom` de fora).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn width(&self) -> u32 {
        (self.right - self.left).max(0) as u32
    }

    pub fn height(&self) -> u32 {
        (self.bottom - self.top).max(0) as u32
    }

    /// Se este retângulo cobre `other` inteiro. Um jogo sem bordas costuma ter o retângulo igual
    /// ao do monitor; alguns passam um pouco (a borda invisível de uma janela maximizada não conta
    /// aqui, porque ela não cobre a barra de tarefas).
    pub fn covers(&self, other: &Rect) -> bool {
        self.left <= other.left
            && self.top <= other.top
            && self.right >= other.right
            && self.bottom >= other.bottom
            && other.width() > 0
            && other.height() > 0
    }
}

/// A janela em primeiro plano, como o Windows disse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Foreground {
    /// O `HWND`, como número.
    pub hwnd: isize,
    pub pid: u32,
    /// O caminho do `.exe`.
    pub exe: String,
    /// A classe da janela: a área de trabalho e a barra de tarefas também cobrem o monitor.
    pub class: String,
    pub rect: Rect,
    /// O monitor onde ela está (o retângulo inteiro, com a barra de tarefas).
    pub monitor: Rect,
}

/// As classes das janelas do próprio Windows que cobrem o monitor sem ser tela cheia.
const SHELL_CLASSES: [&str; 5] = [
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Windows.UI.Core.CoreWindow",
];

/// Onde o overlay aparece.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub hwnd: isize,
    pub pid: u32,
    pub exe: String,
    /// O nome do jogo, ou o do `.exe` sem a extensão para um aplicativo.
    pub name: String,
    pub game: bool,
    pub monitor: Rect,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Nada para mostrar: esconde.
    None,
    /// A janela em primeiro plano é do próprio Ashtar fora a principal (o overlay aberto, o aviso
    /// clicado): fica como está.
    Keep,
    /// Um jogo ou aplicativo em tela cheia exclusiva: não mostra, e a lista anota.
    Exclusive(Target),
    /// Desligado na lista das configurações.
    Disabled(Target),
    Show(Target),
}

/// O que se sabe além da janela.
pub struct Context<'a> {
    pub settings: &'a OverlaySettings,
    /// O nome do jogo do processo, se for um (ADR 0033).
    pub game: Option<String>,
    /// O Windows diz `QUNS_RUNNING_D3D_FULL_SCREEN`.
    pub exclusive: bool,
    /// O processo do Ashtar e o `HWND` da janela principal.
    pub own_pid: u32,
    pub main_hwnd: Option<isize>,
}

/// O veredito para a janela em primeiro plano agora (`None`: nenhuma).
pub fn judge(foreground: Option<&Foreground>, context: &Context<'_>) -> Verdict {
    let Some(window) = foreground else {
        return Verdict::None;
    };
    if window.pid == context.own_pid {
        return if Some(window.hwnd) == context.main_hwnd {
            Verdict::None
        } else {
            Verdict::Keep
        };
    }
    let prefs = &context.settings.prefs;
    if !prefs.enabled || SHELL_CLASSES.contains(&window.class.as_str()) {
        return Verdict::None;
    }
    let covers = window.rect.covers(&window.monitor);
    let game = context.game.is_some();
    if !(game || covers && prefs.fullscreen_apps) {
        return Verdict::None;
    }
    let target = Target {
        hwnd: window.hwnd,
        pid: window.pid,
        exe: window.exe.clone(),
        name: context
            .game
            .clone()
            .unwrap_or_else(|| app_name(&window.exe)),
        game,
        monitor: window.monitor,
    };
    if !context.settings.allows(&window.exe) {
        Verdict::Disabled(target)
    } else if context.exclusive {
        Verdict::Exclusive(target)
    } else {
        Verdict::Show(target)
    }
}

/// O nome de um aplicativo pelo `.exe`: `C:\...\vlc.exe` vira `vlc`.
pub fn app_name(exe: &str) -> String {
    let file = exe.rsplit(['\\', '/']).next().unwrap_or(exe);
    let stem = file
        .len()
        .checked_sub(4)
        .filter(|&at| file.is_char_boundary(at) && file[at..].eq_ignore_ascii_case(".exe"))
        .map_or(file, |at| &file[..at]);
    stem.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MONITOR: Rect = Rect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };

    fn window(rect: Rect) -> Foreground {
        Foreground {
            hwnd: 42,
            pid: 7,
            exe: r"C:\Jogos\cs2.exe".into(),
            class: "SDL_app".into(),
            rect,
            monitor: MONITOR,
        }
    }

    fn context<'a>(settings: &'a OverlaySettings, game: Option<&str>) -> Context<'a> {
        Context {
            settings,
            game: game.map(str::to_owned),
            exclusive: false,
            own_pid: 1,
            main_hwnd: Some(100),
        }
    }

    fn shown(verdict: Verdict) -> Target {
        match verdict {
            Verdict::Show(target) => target,
            other => panic!("esperava Show, veio {other:?}"),
        }
    }

    #[test]
    fn jogo_reconhecido_aparece_mesmo_em_janela() {
        let settings = OverlaySettings::default();
        let small = Rect {
            left: 100,
            top: 100,
            right: 900,
            bottom: 700,
        };
        let target = shown(judge(
            Some(&window(small)),
            &context(&settings, Some("Counter-Strike 2")),
        ));
        assert_eq!(target.name, "Counter-Strike 2");
        assert!(target.game);
        assert_eq!(target.monitor, MONITOR);
    }

    #[test]
    fn aplicativo_so_aparece_cobrindo_o_monitor() {
        let settings = OverlaySettings::default();
        let maximized = Rect {
            left: -8,
            top: -8,
            right: 1928,
            bottom: 1040,
        };
        assert_eq!(
            judge(Some(&window(maximized)), &context(&settings, None)),
            Verdict::None
        );
        let target = shown(judge(Some(&window(MONITOR)), &context(&settings, None)));
        assert_eq!(target.name, "cs2");
        assert!(!target.game);
    }

    #[test]
    fn sem_aplicativos_em_tela_cheia_so_jogos() {
        let mut settings = OverlaySettings::default();
        settings.prefs.fullscreen_apps = false;
        assert_eq!(
            judge(Some(&window(MONITOR)), &context(&settings, None)),
            Verdict::None
        );
        assert!(matches!(
            judge(Some(&window(MONITOR)), &context(&settings, Some("CS2"))),
            Verdict::Show(_)
        ));
    }

    #[test]
    fn a_area_de_trabalho_nao_e_tela_cheia() {
        let settings = OverlaySettings::default();
        let mut desktop = window(MONITOR);
        desktop.class = "WorkerW".into();
        assert_eq!(
            judge(Some(&desktop), &context(&settings, None)),
            Verdict::None
        );
    }

    #[test]
    fn o_proprio_ashtar() {
        let settings = OverlaySettings::default();
        let mut own = window(MONITOR);
        own.pid = 1;
        own.hwnd = 100;
        assert_eq!(judge(Some(&own), &context(&settings, None)), Verdict::None);
        own.hwnd = 101;
        assert_eq!(judge(Some(&own), &context(&settings, None)), Verdict::Keep);
    }

    #[test]
    fn chave_geral_lista_e_tela_cheia_exclusiva() {
        let mut settings = OverlaySettings::default();
        settings.prefs.enabled = false;
        assert_eq!(
            judge(Some(&window(MONITOR)), &context(&settings, Some("CS2"))),
            Verdict::None
        );
        settings.prefs.enabled = true;
        settings.saw(r"C:\Jogos\cs2.exe", "CS2", true, false, 0);
        settings.set_app_enabled(r"C:\Jogos\CS2.exe", false);
        assert!(matches!(
            judge(Some(&window(MONITOR)), &context(&settings, Some("CS2"))),
            Verdict::Disabled(_)
        ));
        settings.set_app_enabled(r"C:\Jogos\cs2.exe", true);
        let mut exclusive = context(&settings, Some("CS2"));
        exclusive.exclusive = true;
        assert!(matches!(
            judge(Some(&window(MONITOR)), &exclusive),
            Verdict::Exclusive(_)
        ));
        assert_eq!(judge(None, &exclusive), Verdict::None);
    }

    #[test]
    fn cobre_confere_os_quatro_lados() {
        let inside = Rect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1079,
        };
        assert!(!inside.covers(&MONITOR));
        assert!(MONITOR.covers(&MONITOR));
        let second = Rect {
            left: 1920,
            top: 0,
            right: 4480,
            bottom: 1440,
        };
        assert!(second.covers(&second));
        assert!(!MONITOR.covers(&second));
        assert!(!MONITOR.covers(&Rect::default()));
        assert_eq!(second.width(), 2560);
        assert_eq!(second.height(), 1440);
    }

    #[test]
    fn nome_do_aplicativo() {
        assert_eq!(app_name(r"C:\Program Files\VLC\vlc.exe"), "vlc");
        assert_eq!(app_name(r"C:\x\Chrome.EXE"), "Chrome");
        assert_eq!(app_name("semextensao"), "semextensao");
        assert_eq!(app_name(r"C:\x\çã.exe"), "çã");
    }
}
