//! O que o reconhecimento do jogo pergunta ao Linux (ADR 0042): os processos pelo `/proc`, a janela
//! em primeiro plano pelo compositor (`wayland.rs`), a pasta da Steam e os jogos do Heroic.
//!
//! Um jogo do Windows roda pelo Wine ou pelo Proton: o executável do processo é o do Wine, e o
//! `.exe` do jogo está na linha de comando, com o caminho do Windows. Aqui ele vira o caminho de
//! verdade, para o catálogo reconhecer pela pasta da Steam ou pela lista do Discord.

use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};

use super::catalog::{normalize, InstalledGame, Source};
use super::launchers::InstalledProgram;

/// Os meus processos agora: o pid e o pid de quem o abriu.
pub fn processes() -> Vec<(u32, u32)> {
    // SAFETY: sem argumentos nem estado.
    let me = unsafe { libc::getuid() };
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let pid: u32 = entry.file_name().to_str()?.parse().ok()?;
            if entry.metadata().ok()?.uid() != me {
                return None;
            }
            Some((pid, stat(pid)?.parent))
        })
        .collect()
}

struct Stat {
    state: char,
    parent: u32,
    /// Quando abriu, em tiques desde que o computador ligou.
    started: u64,
}

fn stat(pid: u32) -> Option<Stat> {
    parse_stat(&std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
}

/// O nome do processo vem entre parênteses e pode ter espaços e parênteses: conta do último `)`.
fn parse_stat(text: &str) -> Option<Stat> {
    let fields: Vec<&str> = text.rsplit_once(')')?.1.split_whitespace().collect();
    Some(Stat {
        state: fields.first()?.chars().next()?,
        parent: fields.get(1)?.parse().ok()?,
        started: fields.get(19)?.parse().ok()?,
    })
}

fn started_ms(stat: &Stat) -> i64 {
    static BOOT: OnceLock<(i64, i64)> = OnceLock::new();
    let (boot, ticks) = *BOOT.get_or_init(|| {
        let boot = std::fs::read_to_string("/proc/stat")
            .ok()
            .and_then(|text| {
                text.lines()
                    .find_map(|line| line.strip_prefix("btime "))
                    .and_then(|value| value.trim().parse().ok())
            })
            .unwrap_or(0);
        // SAFETY: só lê uma constante do sistema.
        let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
        (boot, if ticks > 0 { ticks } else { 100 })
    });
    boot * 1000 + (stat.started as i64) * 1000 / ticks
}

/// O executável do processo `pid` (o `.exe`, num jogo do Windows) e quando ele abriu.
pub fn process_info(pid: u32) -> Option<(String, i64)> {
    let started = started_ms(&stat(pid)?);
    Some((program(pid)?, started))
}

/// Se o processo `pid`, aberto em `started`, ainda roda.
pub fn still_running(pid: u32, started: i64) -> bool {
    stat(pid).is_some_and(|stat| !matches!(stat.state, 'Z' | 'X') && started_ms(&stat) == started)
}

fn program(pid: u32) -> Option<String> {
    let proc = PathBuf::from(format!("/proc/{pid}"));
    let exe = std::fs::read_link(proc.join("exe")).ok()?;
    let exe = exe.to_string_lossy();
    let exe = exe.strip_suffix(" (deleted)").unwrap_or(&exe);
    let file = exe.rsplit('/').next().unwrap_or(exe);
    if is_wine(file) {
        let args = arguments(&proc);
        let windows = args
            .iter()
            .find(|arg| arg.to_ascii_lowercase().ends_with(".exe"))?;
        let cwd = std::fs::read_link(proc.join("cwd")).ok();
        let path = unix_path(windows, prefix(&proc).as_deref(), cwd.as_deref());
        // Os serviços do próprio Wine (`services.exe`, `explorer.exe`...).
        return (!normalize(&path).contains("/drive_c/windows/")).then_some(path);
    }
    if file == "java" && arguments(&proc).iter().any(|arg| is_minecraft(arg)) {
        // A lista do Discord conhece o Minecraft pelo nome do Java no Windows.
        return Some(format!("{}w.exe", exe));
    }
    Some(exe.to_owned())
}

fn is_wine(file: &str) -> bool {
    matches!(
        file,
        "wine" | "wine64" | "wine-preloader" | "wine64-preloader" | "wineloader" | "wineloader64"
    )
}

fn is_minecraft(argument: &str) -> bool {
    let argument = argument.to_ascii_lowercase();
    argument.starts_with("net.minecraft")
        || argument.starts_with("org.prismlauncher")
        || argument.starts_with("net.fabricmc")
        || argument.starts_with("cpw.mods")
        || argument == "--gamedir"
}

fn arguments(proc: &Path) -> Vec<String> {
    list(&proc.join("cmdline"))
}

/// Uma lista do `/proc`, separada por zeros.
fn list(path: &Path) -> Vec<String> {
    std::fs::read(path)
        .unwrap_or_default()
        .split(|byte| *byte == 0)
        .filter(|item| !item.is_empty())
        .map(|item| String::from_utf8_lossy(item).into_owned())
        .collect()
}

fn environment(proc: &Path) -> HashMap<String, String> {
    list(&proc.join("environ"))
        .into_iter()
        .filter_map(|item| {
            let (key, value) = item.split_once('=')?;
            Some((key.to_owned(), value.to_owned()))
        })
        .collect()
}

/// A pasta do Wine do processo (a que tem o `drive_c`).
fn prefix(proc: &Path) -> Option<PathBuf> {
    let environment = environment(proc);
    if let Some(prefix) = environment.get("WINEPREFIX") {
        return Some(PathBuf::from(prefix));
    }
    if let Some(data) = environment.get("STEAM_COMPAT_DATA_PATH") {
        return Some(Path::new(data).join("pfx"));
    }
    environment
        .get("HOME")
        .map(|home| Path::new(home).join(".wine"))
}

/// `Z:\home\kid\Jogo.exe` → `/home/kid/Jogo.exe`; `C:\Jogo\Jogo.exe` → `<prefixo>/drive_c/Jogo/Jogo.exe`.
fn unix_path(windows: &str, prefix: Option<&Path>, cwd: Option<&Path>) -> String {
    let path = windows.replace('\\', "/");
    if path.starts_with('/') {
        return path;
    }
    let mut chars = path.chars();
    if let (Some(drive), Some(':')) = (chars.next(), chars.next()) {
        let rest = chars.as_str().trim_start_matches('/');
        let drive = drive.to_ascii_lowercase();
        if drive == 'z' {
            return format!("/{rest}");
        }
        if let Some(prefix) = prefix {
            let root = if drive == 'c' {
                prefix.join("drive_c")
            } else {
                // As outras letras são atalhos do prefixo para pastas do computador.
                let link = prefix.join("dosdevices").join(format!("{drive}:"));
                std::fs::canonicalize(&link).unwrap_or(link)
            };
            return root.join(rest).to_string_lossy().into_owned();
        }
        return path;
    }
    cwd.map_or(path.clone(), |cwd| {
        cwd.join(path).to_string_lossy().into_owned()
    })
}

// --- A janela em primeiro plano ---

/// O processo da janela em primeiro plano: o pid, o executável e quando abriu.
pub fn foreground() -> Option<(u32, String, i64)> {
    let window = crate::wayland::active_toplevel()?;
    let pid = pid_of(&window)?;
    let (exe, started) = process_info(pid)?;
    Some((pid, exe, started))
}

/// O processo de uma janela. O compositor só dá o nome do aplicativo, e é por ele que se procura:
/// um jogo da Steam é `steam_app_<id>`, um do Wine leva o nome do `.exe`, e os outros costumam
/// usar o nome do programa.
pub fn pid_of(window: &crate::wayland::Toplevel) -> Option<u32> {
    /// A última resposta de cada janela, com a hora em que o processo abriu.
    static KNOWN: Mutex<Option<HashMap<u64, (u32, i64)>>> = Mutex::new(None);

    if window.app_id.is_empty() {
        return None;
    }
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    let known = known.get_or_insert_with(HashMap::new);
    if let Some(&(pid, started)) = known.get(&window.id) {
        if still_running(pid, started) {
            return Some(pid);
        }
    }
    known.retain(|id, _| crate::wayland::is_open(*id));
    let found = processes()
        .into_iter()
        .filter(|&(pid, _)| belongs(pid, &window.app_id))
        .filter_map(|(pid, _)| Some((pid, started_ms(&stat(pid)?))))
        // O jogo é o último que o lançador abriu.
        .max_by_key(|&(pid, started)| (started, pid))?;
    known.insert(window.id, found);
    Some(found.0)
}

fn belongs(pid: u32, app_id: &str) -> bool {
    if let Some(steam) = app_id.strip_prefix("steam_app_") {
        let environment = environment(Path::new(&format!("/proc/{pid}")));
        let same = ["SteamAppId", "SteamGameId"]
            .iter()
            .any(|key| environment.get(*key).is_some_and(|id| id == steam));
        // Junto do jogo rodam o Proton e os serviços do Wine, com o mesmo id.
        return same
            && process_info(pid).is_some_and(|(exe, _)| {
                let exe = normalize(&exe);
                exe.ends_with(".exe") && !exe.contains("/drive_c/program files (x86)/steam/")
            });
    }
    process_info(pid).is_some_and(|(exe, _)| same_name(&exe, app_id))
}

/// `/opt/jogo/Celeste.bin.x86_64` é o programa de `celeste`; `org.mozilla.firefox`, o de `firefox`.
fn same_name(exe: &str, app_id: &str) -> bool {
    let exe = normalize(exe);
    let file = exe.rsplit('/').next().unwrap_or(&exe);
    let app_id = app_id.to_lowercase();
    if file == app_id {
        return true;
    }
    let stem = file.split('.').next().unwrap_or(file);
    let last = app_id
        .trim_end_matches(".exe")
        .rsplit('.')
        .next()
        .unwrap_or(&app_id);
    !stem.is_empty() && stem == last
}

/// O processo pai de `pid`, pelo `/proc`.
pub fn parent_of(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // O nome do programa vem entre parênteses e pode ter espaços: conta a partir do último.
    let after = stat.rsplit_once(')')?.1;
    after.split_whitespace().nth(1)?.parse().ok()
}

/// Se `pid` é `ancestor` ou descende dele.
pub fn descends_from(pid: u32, ancestor: u32, parent: impl Fn(u32) -> Option<u32>) -> bool {
    let mut current = pid;
    // O limite só protege de um laço num `/proc` mudando no meio da leitura.
    for _ in 0..64 {
        if current == ancestor {
            return true;
        }
        match parent(current) {
            Some(next) if next > 1 => current = next,
            _ => return false,
        }
    }
    false
}

/// O jogo da Steam que abriu o processo, pelo ambiente que ela põe em todos eles.
fn steam_game(pid: u32) -> Option<String> {
    let mut environment = environment(Path::new(&format!("/proc/{pid}")));
    environment
        .remove("SteamAppId")
        .filter(|id| !id.is_empty() && id != "0")
}

/// Se o som de `pid` é do programa `program`: ele mesmo, um filho dele, ou outro processo do mesmo
/// jogo da Steam (no Proton, eles não são filhos uns dos outros).
pub fn belongs_to(pid: u32, program: u32) -> bool {
    descends_from(pid, program, parent_of)
        || steam_game(pid).is_some_and(|game| steam_game(program) == Some(game))
}

/// O processo principal do programa de `pid`: sobe enquanto o pai é o mesmo executável.
pub fn owner(pid: u32) -> u32 {
    let Some(exe) = program(pid) else {
        return pid;
    };
    let mut current = pid;
    for _ in 0..64 {
        match parent_of(current) {
            Some(next) if next > 1 && program(next).as_deref() == Some(exe.as_str()) => {
                current = next;
            }
            _ => break,
        }
    }
    current
}

/// O programa de uma janela, pelo `app_id` dela, para escolher o som. `None`: não achou, ou ele roda
/// num Flatpak, onde o número do processo que o som traz é outro.
pub fn program_of_window(app_id: &str) -> Option<u32> {
    if app_id.is_empty() {
        return None;
    }
    let all: Vec<u32> = processes().into_iter().map(|(pid, _)| pid).collect();
    let mut found: Vec<u32> = all
        .iter()
        .copied()
        .filter(|&pid| belongs(pid, app_id))
        .collect();
    if found.is_empty() && !app_id.starts_with("steam_app_") {
        found = all
            .into_iter()
            .filter(|&pid| program(pid).is_some_and(|exe| similar_name(&exe, app_id)))
            .collect();
    }
    let newest = found
        .into_iter()
        .filter_map(|pid| Some((started_ms(&stat(pid)?), pid)))
        .max()?
        .1;
    let owner = owner(newest);
    (!Path::new(&format!("/proc/{owner}/root/.flatpak-info")).exists()).then_some(owner)
}

/// `brave-browser` é a janela de `/opt/brave-bin/brave`; `google-chrome`, a de `chrome`: basta uma
/// palavra em comum, fora as que servem para qualquer programa.
fn similar_name(exe: &str, app_id: &str) -> bool {
    const COMMON: [&str; 14] = [
        "com", "org", "net", "app", "bin", "desktop", "client", "browser", "stable", "beta",
        "launcher", "gnome", "kde", "github",
    ];
    fn words(text: &str) -> Vec<String> {
        text.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| word.len() > 2 && !COMMON.contains(word))
            .map(str::to_owned)
            .collect()
    }
    let file = words(exe.rsplit('/').next().unwrap_or(exe));
    words(app_id).iter().any(|word| file.contains(word))
}

/// No Linux, o "id da janela" do Adicionar jogo é o processo ([`programs`]).
pub fn window_exe(id: u64) -> Option<String> {
    process_info(u32::try_from(id).ok()?).map(|(exe, _)| exe)
}

/// Os programas abertos que podem ser um jogo: os do Windows e os que não são do sistema.
pub fn programs() -> Vec<(u32, String)> {
    let me = std::process::id();
    let mut found: Vec<(u32, String)> = processes()
        .into_iter()
        .filter(|&(pid, _)| pid != me)
        .filter_map(|(pid, _)| Some((pid, program(pid)?)))
        .filter(|(_, exe)| {
            exe.to_ascii_lowercase().ends_with(".exe")
                || !["/usr/", "/bin/", "/sbin/", "/lib", "/app/"]
                    .iter()
                    .any(|system| exe.starts_with(system))
        })
        .collect();
    found.sort_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)));
    found.dedup_by(|a, b| a.1 == b.1);
    found
}

// --- Os launchers ---

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// A pasta da Steam, do pacote do sistema ou do Flatpak.
pub fn steam_root() -> Option<PathBuf> {
    let home = home()?;
    [
        ".local/share/Steam",
        ".steam/steam",
        ".steam/root",
        ".var/app/com.valvesoftware.Steam/.local/share/Steam",
    ]
    .iter()
    .map(|path| home.join(path))
    .find(|path| path.join("steamapps").is_dir())
    .map(|path| std::fs::canonicalize(&path).unwrap_or(path))
}

pub fn installed_programs() -> Vec<InstalledProgram> {
    Vec::new()
}

/// Os jogos do Heroic (a Epic e a GOG no Linux).
pub fn heroic_games() -> Vec<InstalledGame> {
    let Some(home) = home() else {
        return Vec::new();
    };
    [
        ".config/heroic",
        ".var/app/com.heroicgameslauncher.hgl/config/heroic",
    ]
    .iter()
    .flat_map(|path| heroic(&home.join(path)))
    .collect()
}

fn heroic(root: &Path) -> Vec<InstalledGame> {
    let read = |path: &str| -> Option<serde_json::Value> {
        serde_json::from_str(&std::fs::read_to_string(root.join(path)).ok()?).ok()
    };
    let mut games = Vec::new();
    let mut add = |name: Option<&str>, dir: Option<&str>, source| {
        if let (Some(name), Some(dir)) = (name, dir) {
            games.push(InstalledGame {
                dir: normalize(dir),
                name: name.trim().to_owned(),
                source,
                steam_app_id: None,
            });
        }
    };
    if let Some(epic) = read("legendaryConfig/legendary/installed.json") {
        for game in epic.as_object().into_iter().flat_map(|map| map.values()) {
            add(
                game["title"].as_str(),
                game["install_path"].as_str(),
                Source::Epic,
            );
        }
    }
    if let Some(gog) = read("gog_store/installed.json") {
        let library = read("store_cache/gog_library.json").unwrap_or_default();
        for game in gog["installed"].as_array().into_iter().flatten() {
            let title = library["games"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|known| known["app_name"] == game["appName"])
                .and_then(|known| known["title"].as_str());
            let dir = game["install_path"].as_str();
            // Sem a lista da loja, o nome da pasta é o do jogo.
            let folder = dir.and_then(|dir| dir.trim_end_matches('/').rsplit('/').next());
            add(title.or(folder), dir, Source::Gog);
        }
    }
    games
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn o_nome_do_processo_pode_ter_parenteses() {
        let stat =
            parse_stat("42 (jogo (x) y) S 7 1 1 0 -1 4194304 1 0 0 0 5 6 0 0 20 0 1 0 98765 1 2 3")
                .unwrap();
        assert_eq!((stat.state, stat.parent, stat.started), ('S', 7, 98765));
        assert!(parse_stat("lixo").is_none());
    }

    #[test]
    fn acha_a_si_mesmo() {
        let me = std::process::id();
        let (exe, started) = process_info(me).unwrap();
        assert_eq!(Path::new(&exe), std::env::current_exe().unwrap());
        assert!(still_running(me, started));
        assert!(!still_running(me, started - 5000));
        assert!(processes().iter().any(|&(pid, _)| pid == me));
        // Abriu agora há pouco: a conta com a hora do boot está certa.
        let age = super::super::now_ms() - started;
        assert!((-2000..600_000).contains(&age), "{age}");
    }

    #[test]
    fn os_caminhos_do_wine() {
        let prefix = Some(Path::new("/home/kid/pfx"));
        let cwd = Some(Path::new("/jogos/Hades"));
        assert_eq!(
            unix_path(r"Z:\home\kid\Hades\Hades.exe", prefix, cwd),
            "/home/kid/Hades/Hades.exe"
        );
        assert_eq!(
            unix_path(r"C:\Riot Games\LoL\LeagueClient.exe", prefix, cwd),
            "/home/kid/pfx/drive_c/Riot Games/LoL/LeagueClient.exe"
        );
        assert_eq!(
            unix_path(r"x64\Hades.exe", prefix, cwd),
            "/jogos/Hades/x64/Hades.exe"
        );
        assert_eq!(unix_path("/jogos/a.exe", None, None), "/jogos/a.exe");
    }

    #[test]
    fn a_janela_e_o_programa_pelo_nome() {
        assert!(same_name("/opt/celeste/Celeste.bin.x86_64", "Celeste"));
        assert!(same_name("/usr/lib/firefox/firefox", "org.mozilla.firefox"));
        assert!(same_name(
            "/j/League of Legends.exe",
            "league of legends.exe"
        ));
        assert!(!same_name("/usr/bin/foot", "firefox"));
    }

    #[test]
    fn a_janela_do_navegador_e_o_programa_dele() {
        assert!(similar_name("/opt/brave-bin/brave", "brave-browser"));
        assert!(similar_name("/opt/google/chrome/chrome", "google-chrome"));
        assert!(similar_name("/opt/vivaldi/vivaldi-bin", "vivaldi-stable"));
        assert!(!similar_name("/usr/bin/gnome-shell", "org.gnome.Nautilus"));
        assert!(!similar_name("/opt/spotify/spotify", "brave-browser"));
    }

    #[test]
    fn um_filho_do_mesmo_executavel_leva_ao_principal() {
        let me = std::process::id();
        assert!(belongs_to(me, me));
        assert!(!belongs_to(parent_of(me).unwrap(), me));
        assert_eq!(owner(me), me);
    }

    #[test]
    fn os_jogos_do_heroic() {
        let dir = std::env::temp_dir().join(format!("ashtar-heroic-{}", std::process::id()));
        for (file, text) in [
            (
                "legendaryConfig/legendary/installed.json",
                r#"{"abc":{"title":"Alan Wake 2","install_path":"/jogos/AlanWake2"}}"#,
            ),
            (
                "gog_store/installed.json",
                r#"{"installed":[{"appName":"1","install_path":"/jogos/The Witcher 3"},
                    {"appName":"2","install_path":"/jogos/cp77"}]}"#,
            ),
            (
                "store_cache/gog_library.json",
                r#"{"games":[{"app_name":"2","title":"Cyberpunk 2077"}]}"#,
            ),
        ] {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let games: Vec<(String, String)> = heroic(&dir)
            .into_iter()
            .map(|game| (game.name, game.dir))
            .collect();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            games,
            [
                ("Alan Wake 2".into(), "/jogos/alanwake2".into()),
                ("The Witcher 3".into(), "/jogos/the witcher 3".into()),
                ("Cyberpunk 2077".into(), "/jogos/cp77".into()),
            ]
        );
    }
}
