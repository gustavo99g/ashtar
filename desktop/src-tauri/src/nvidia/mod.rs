//! O cursor que some nos jogos OpenGL em tela cheia com placa NVIDIA (ADR 0043).
//!
//! Em tela cheia, o driver da NVIDIA mostra um jogo OpenGL direto no monitor, fora do compositor do
//! Windows. Durante uma captura, o Windows passa a desenhar o cursor pelo compositor, e ele fica
//! embaixo do jogo: some para quem joga e continua na transmissão. A opção "Vulkan/OpenGL present
//! method" do driver, em "Prefer layered on DXGI Swapchain", faz o jogo passar pelo caminho normal.
//!
//! O Ashtar liga essa opção sozinho, só no perfil do jogo e só nos que usam OpenGL. O driver lê o
//! perfil quando o jogo abre, então vale a partir da próxima vez.
//!
//! - este arquivo: o que fazer com o que o driver respondeu (lógica pura) e quando olhar;
//! - `drs.rs`: a conversa com a `nvapi64.dll` e as janelas que o driver cria.

#[cfg(target_os = "windows")]
mod drs;

/// "Prefer layered on DXGI Swapchain".
const PREFER_DXGI: u32 = 1;

/// Quantas voltas olhar um jogo em primeiro plano até desistir de achar o OpenGL nele (a tarefa
/// roda a cada 2 s, e um jogo pode demorar a criar a parte gráfica).
const MAX_LOOKS: u32 = 15;

/// O valor da opção que vale hoje para o jogo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Current {
    value: u32,
    /// Escolhido pela pessoa no perfil do próprio jogo.
    chosen: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// A opção foi ligada agora.
    Applied,
    /// Já estava ligada, no jogo ou para todos.
    AlreadyOn,
    /// A pessoa escolheu outro valor para este jogo: fica o dela.
    UserChoice,
}

/// O que fazer com a opção: `None` é ligar.
fn keep(current: Option<Current>) -> Option<Outcome> {
    match current {
        Some(current) if current.value == PREFER_DXGI => Some(Outcome::AlreadyOn),
        Some(current) if current.chosen => Some(Outcome::UserChoice),
        _ => None,
    }
}

/// O caminho do `.exe` como a NVAPI pede (`c:/pasta/jogo.exe`), em minúsculas: a chave do jogo no
/// perfil da NVIDIA. Com o caminho inteiro, outro programa de mesmo nome (`game.exe`) fica de fora.
pub fn exe_path(exe: &str) -> String {
    exe.replace('\\', "/").to_lowercase()
}

/// Liga a opção para o jogo `exe` (o caminho, de [`exe_path`]).
///
/// # Bloqueia
///
/// O driver lê e grava o arquivo de perfis dele.
pub fn show_cursor_when_shared(exe: &str, game: &str) -> Result<Outcome, String> {
    #[cfg(target_os = "windows")]
    return drs::prefer_dxgi(exe, game);
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (exe, game, keep(None));
        Err("só no Windows".into())
    }
}

/// Se o processo `pid` desenha com o OpenGL da NVIDIA.
fn uses_opengl(pid: u32) -> bool {
    #[cfg(target_os = "windows")]
    return drs::uses_opengl(pid);
    #[cfg(not(target_os = "windows"))]
    {
        let _ = pid;
        false
    }
}

/// O jogo em primeiro plano que está sendo olhado, para não repetir à toa.
#[derive(Debug, Default)]
pub struct Watch {
    /// O processo: o pid e quando abriu.
    process: Option<(u32, i64)>,
    looks: u32,
}

impl Watch {
    /// Uma volta com o jogo `process` em primeiro plano. Devolve `true` uma vez só por processo,
    /// quando descobre que ele usa o OpenGL da NVIDIA.
    pub fn found_opengl(&mut self, process: (u32, i64)) -> bool {
        self.look(process, uses_opengl)
    }

    fn look(&mut self, process: (u32, i64), opengl: impl Fn(u32) -> bool) -> bool {
        if self.process != Some(process) {
            self.process = Some(process);
            self.looks = 0;
        }
        if self.looks >= MAX_LOOKS {
            return false;
        }
        self.looks += 1;
        let found = opengl(process.0);
        if found {
            self.looks = MAX_LOOKS;
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn liga_so_quando_ninguem_escolheu() {
        let current = |value, chosen| Some(Current { value, chosen });
        assert_eq!(keep(None), None);
        // O automático e o valor que veio do driver podem ser trocados.
        assert_eq!(keep(current(2, false)), None);
        assert_eq!(keep(current(0, false)), None);
        assert_eq!(keep(current(1, false)), Some(Outcome::AlreadyOn));
        assert_eq!(keep(current(1, true)), Some(Outcome::AlreadyOn));
        assert_eq!(keep(current(0, true)), Some(Outcome::UserChoice));
        assert_eq!(keep(current(2, true)), Some(Outcome::UserChoice));
    }

    #[test]
    fn o_jogo_e_conhecido_pelo_caminho_do_exe() {
        let path = "c:/steam/brotato/brotato.exe";
        assert_eq!(exe_path(r"C:\Steam\Brotato\Brotato.exe"), path);
        assert_eq!(exe_path(path), path);
    }

    #[test]
    fn olha_cada_processo_ate_achar_ou_desistir() {
        let mut watch = Watch::default();
        // O jogo ainda está abrindo, e depois cria o OpenGL: avisa uma vez só.
        assert!(!watch.look((1, 10), |_| false));
        assert!(watch.look((1, 10), |_| true));
        assert!(!watch.look((1, 10), |_| true));
        // O mesmo pid em outro processo é outro jogo.
        for _ in 0..MAX_LOOKS {
            assert!(!watch.look((1, 20), |_| false));
        }
        assert!(!watch.look((1, 20), |_| true));
    }
}
