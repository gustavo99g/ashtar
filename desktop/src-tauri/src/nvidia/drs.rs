//! Os perfis de jogo do driver da NVIDIA (DRS, da NVAPI) e como saber que um jogo usa o OpenGL dele.
//!
//! A `nvapi64.dll` vem com o driver e só exporta a `nvapi_QueryInterface`, que devolve cada função
//! pelo número dela. Os números e as estruturas são os do `nvapi.h` público.

use std::ffi::c_void;
use std::mem::size_of;

use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE, HWND, LPARAM};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowThreadProcessId,
};

use super::{keep, Current, Outcome, PREFER_DXGI};

/// `OGL_CPL_PREFER_DXPRESENT_ID`, do `NvApiDriverSettings.h`: "Vulkan/OpenGL present method".
const PRESENT_METHOD: u32 = 0x20D6_90F8;
/// A janela escondida que o OpenGL da NVIDIA cria no processo do jogo.
const OPENGL_WINDOW: &str = "NVOpenGLPbuffer";

const UNICODE_MAX: usize = 2048;
const BINARY_MAX: usize = 4096;

type Status = i32;
const OK: Status = 0;
const INVALID_USER_PRIVILEGE: Status = -137;
const SETTING_NOT_FOUND: Status = -160;
const PROFILE_NOT_FOUND: Status = -163;
const EXECUTABLE_NOT_FOUND: Status = -166;

/// `NVDRS_CURRENT_PROFILE_LOCATION`: o valor está no perfil do próprio jogo.
const IN_THIS_PROFILE: u32 = 0;

type Text = [u16; UNICODE_MAX];
type Handle = *mut c_void;

/// `NVDRS_PROFILE_V1`.
#[repr(C)]
struct Profile {
    version: u32,
    name: Text,
    gpu_support: u32,
    is_predefined: u32,
    apps: u32,
    settings: u32,
}

/// `NVDRS_APPLICATION_V1`.
#[repr(C)]
struct Application {
    version: u32,
    is_predefined: u32,
    name: Text,
    friendly_name: Text,
    launcher: Text,
}

/// A união dos valores de uma opção. Só o número interessa aqui; o maior dos membros é o
/// `NVDRS_BINARY_SETTING`.
#[repr(C)]
struct Value {
    number: u32,
    rest: [u8; BINARY_MAX],
}

/// `NVDRS_SETTING_V1`.
#[repr(C)]
struct Setting {
    version: u32,
    name: Text,
    id: u32,
    /// 0 é `NVDRS_DWORD_TYPE`.
    kind: u32,
    location: u32,
    is_current_predefined: u32,
    is_predefined_valid: u32,
    predefined: Value,
    current: Value,
}

// Os tamanhos do `nvapi.h`: o driver recusa uma estrutura de outro tamanho.
const _: () = assert!(size_of::<Profile>() == 0x1014);
const _: () = assert!(size_of::<Application>() == 0x3008);
const _: () = assert!(size_of::<Setting>() == 0x3020);

/// Uma estrutura da NVAPI feita só de números, que pode começar zerada.
///
/// # Safety
///
/// O tipo precisa ser `repr(C)`, valer com todos os bytes em zero e começar pelo `version: u32`.
unsafe trait Versioned: Sized {
    fn new() -> Box<Self> {
        // SAFETY: garantido por quem implementa: zero é um valor válido, e o primeiro campo é o
        // `u32` da versão (o `MAKE_NVAPI_VERSION`: o tamanho e o número 1).
        unsafe {
            let mut value: Box<Self> = Box::new(std::mem::zeroed());
            std::ptr::from_mut(&mut *value)
                .cast::<u32>()
                .write(size_of::<Self>() as u32 | (1 << 16));
            value
        }
    }
}
// SAFETY: as três são `repr(C)`, só de inteiros, e começam pela versão.
unsafe impl Versioned for Profile {}
// SAFETY: idem.
unsafe impl Versioned for Application {}
// SAFETY: idem.
unsafe impl Versioned for Setting {}

type QueryInterface = unsafe extern "C" fn(u32) -> *const c_void;
type Plain = unsafe extern "C" fn() -> Status;
type CreateSession = unsafe extern "C" fn(*mut Handle) -> Status;
type WithSession = unsafe extern "C" fn(Handle) -> Status;
type FindApplication =
    unsafe extern "C" fn(Handle, *mut u16, *mut Handle, *mut Application) -> Status;
type FindProfile = unsafe extern "C" fn(Handle, *mut u16, *mut Handle) -> Status;
type CreateProfile = unsafe extern "C" fn(Handle, *mut Profile, *mut Handle) -> Status;
type CreateApplication = unsafe extern "C" fn(Handle, Handle, *mut Application) -> Status;
type GetSetting = unsafe extern "C" fn(Handle, Handle, u32, *mut Setting) -> Status;
type SetSetting = unsafe extern "C" fn(Handle, Handle, *mut Setting) -> Status;

/// A DLL do driver, solta no fim.
struct Library(HMODULE);

impl Library {
    /// Só da pasta do sistema, para não pegar uma DLL de mesmo nome de outro lugar.
    fn open() -> Result<Self, String> {
        let name = text("nvapi64.dll");
        // SAFETY: o nome termina em zero e o segundo parâmetro é reservado (nulo).
        let module = unsafe {
            LoadLibraryExW(
                name.as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        };
        if module.is_null() {
            return Err("sem o driver da NVIDIA".into());
        }
        Ok(Self(module))
    }

    fn query(&self) -> Result<QueryInterface, String> {
        // SAFETY: o módulo está carregado e o nome termina em zero.
        let found = unsafe { GetProcAddress(self.0, c"nvapi_QueryInterface".as_ptr().cast()) }
            .ok_or("nvapi64.dll sem a nvapi_QueryInterface")?;
        // SAFETY: a `nvapi_QueryInterface` recebe o número e devolve o ponteiro da função.
        Ok(unsafe {
            std::mem::transmute::<unsafe extern "system" fn() -> isize, QueryInterface>(found)
        })
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: o módulo veio do `LoadLibraryExW` e é solto uma vez só.
        unsafe { FreeLibrary(self.0) };
    }
}

/// Busca a função `id` e a trata como `F`.
///
/// # Safety
///
/// `F` precisa ser o tipo de ponteiro de função que o `nvapi.h` dá para `id`.
unsafe fn function<F: Copy>(query: QueryInterface, id: u32) -> Result<F, String> {
    const { assert!(size_of::<F>() == size_of::<*const c_void>()) };
    // SAFETY: a função aceita qualquer número; um que o driver não conhece devolve nulo.
    let found = unsafe { query(id) };
    if found.is_null() {
        return Err(format!("o driver da NVIDIA não tem a função {id:#x}"));
    }
    // SAFETY: o ponteiro não é nulo, e quem chama garante o tipo.
    Ok(unsafe { std::mem::transmute_copy(&found) })
}

fn check(what: &str, status: Status) -> Result<(), String> {
    match status {
        OK => Ok(()),
        INVALID_USER_PRIVILEGE => Err(format!("{what}: o driver pede administrador")),
        status => Err(format!("{what}: NVAPI {status}")),
    }
}

/// Um texto da NVAPI, cortado no tamanho dela e terminado em zero.
fn text(value: &str) -> Text {
    let mut buffer = [0u16; UNICODE_MAX];
    for (slot, unit) in buffer[..UNICODE_MAX - 1]
        .iter_mut()
        .zip(value.encode_utf16())
    {
        *slot = unit;
    }
    buffer
}

/// Uma sessão do DRS aberta, com os perfis lidos. Fecha a sessão e a NVAPI no fim.
struct Session {
    handle: Handle,
    destroy: WithSession,
    unload: Plain,
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: a sessão está aberta e é fechada uma vez só; a `NvAPI_Unload` faz par com a
        // `NvAPI_Initialize`.
        unsafe {
            if !self.handle.is_null() {
                (self.destroy)(self.handle);
            }
            (self.unload)();
        }
    }
}

/// Liga a opção no perfil do jogo `exe`, criando o perfil se o driver não tem um.
pub fn prefer_dxgi(exe: &str, game: &str) -> Result<Outcome, String> {
    // A ordem importa: a sessão fecha antes de a DLL ser solta.
    let library = Library::open()?;
    let query = library.query()?;

    // SAFETY: cada número e cada tipo são os do `nvapi.h`.
    let (initialize, unload, create_session, destroy, load, save) = unsafe {
        (
            function::<Plain>(query, 0x0150_E828)?,
            function::<Plain>(query, 0xD22B_DD7E)?,
            function::<CreateSession>(query, 0x0694_D52E)?,
            function::<WithSession>(query, 0xDAD9_CFF8)?,
            function::<WithSession>(query, 0x375D_BD6B)?,
            function::<WithSession>(query, 0xFCBC_7E14)?,
        )
    };
    // SAFETY: idem.
    let (find_application, find_profile, create_profile, create_application, get, set) = unsafe {
        (
            function::<FindApplication>(query, 0xEEE5_66B2)?,
            function::<FindProfile>(query, 0x7E4A_9A0B)?,
            function::<CreateProfile>(query, 0xCC17_6068)?,
            function::<CreateApplication>(query, 0x4347_A9DE)?,
            function::<GetSetting>(query, 0x73BF_8338)?,
            function::<SetSetting>(query, 0x577D_D202)?,
        )
    };

    // SAFETY: as chamadas seguem a ordem da NVAPI (iniciar, abrir a sessão, ler, mudar, gravar); a
    // sessão e o perfil são os que o driver devolveu; as estruturas têm a versão e o tamanho que
    // ele confere, e todos os ponteiros são de variáveis vivas.
    unsafe {
        check("NvAPI_Initialize", initialize())?;
        let mut session = Session {
            handle: std::ptr::null_mut(),
            destroy,
            unload,
        };
        check("DRS_CreateSession", create_session(&mut session.handle))?;
        check("DRS_LoadSettings", load(session.handle))?;

        let mut profile: Handle = std::ptr::null_mut();
        let mut name = text(exe);
        let mut application = Application::new();
        let found = find_application(
            session.handle,
            name.as_mut_ptr(),
            &mut profile,
            &mut *application,
        );
        if found == EXECUTABLE_NOT_FOUND {
            let mut title = text(&format!("Ashtar: {game}"));
            let known = find_profile(session.handle, title.as_mut_ptr(), &mut profile);
            if known == PROFILE_NOT_FOUND {
                let mut created = Profile::new();
                created.name = title;
                check(
                    "DRS_CreateProfile",
                    create_profile(session.handle, &mut *created, &mut profile),
                )?;
            } else {
                check("DRS_FindProfileByName", known)?;
            }
            let mut application = Application::new();
            application.name = name;
            application.friendly_name = text(game);
            check(
                "DRS_CreateApplication",
                create_application(session.handle, profile, &mut *application),
            )?;
        } else {
            check("DRS_FindApplicationByName", found)?;
        }

        let mut setting = Setting::new();
        let current = match get(session.handle, profile, PRESENT_METHOD, &mut *setting) {
            SETTING_NOT_FOUND => None,
            status => {
                check("DRS_GetSetting", status)?;
                Some(Current {
                    value: setting.current.number,
                    chosen: setting.location == IN_THIS_PROFILE
                        && setting.is_current_predefined == 0,
                })
            }
        };
        if let Some(outcome) = keep(current) {
            // Sem gravar: um perfil criado acima some com a sessão.
            return Ok(outcome);
        }

        let mut setting = Setting::new();
        setting.id = PRESENT_METHOD;
        setting.current.number = PREFER_DXGI;
        check(
            "DRS_SetSetting",
            set(session.handle, profile, &mut *setting),
        )?;
        check("DRS_SaveSettings", save(session.handle))?;
        Ok(Outcome::Applied)
    }
}

/// Se o processo `pid` tem a janela escondida do OpenGL da NVIDIA. Só lista janelas: não abre o
/// processo do jogo, que um anti-cheat poderia estranhar.
pub fn uses_opengl(pid: u32) -> bool {
    struct Search {
        pid: u32,
        found: bool,
    }

    unsafe extern "system" fn visit(hwnd: HWND, search: LPARAM) -> i32 {
        // SAFETY: `search` é o ponteiro do `Search` abaixo, vivo durante toda a enumeração, que é
        // síncrona e chama um callback por vez.
        let search = unsafe { &mut *(search as *mut Search) };
        let mut pid = 0u32;
        let mut class = [0u16; 64];
        // SAFETY: a janela veio da enumeração (se fechou, as duas chamadas devolvem 0), e os
        // ponteiros são de variáveis locais do tamanho informado.
        let length = unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid != search.pid {
                return 1;
            }
            GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32)
        };
        let class = String::from_utf16_lossy(&class[..length.max(0) as usize]);
        search.found = class.starts_with(OPENGL_WINDOW);
        i32::from(!search.found)
    }

    let mut search = Search { pid, found: false };
    // SAFETY: o callback tem a assinatura certa e `search` vive até a enumeração acabar.
    unsafe { EnumWindows(Some(visit), &mut search as *mut Search as LPARAM) };
    search.found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_estruturas_levam_a_versao_do_driver() {
        assert_eq!(Setting::new().version, 0x0001_3020);
        assert_eq!(Application::new().version, 0x0001_3008);
        assert_eq!(Profile::new().version, 0x0001_1014);
    }

    #[test]
    fn o_texto_termina_em_zero_mesmo_cortado() {
        assert_eq!(text("ab")[..3], [97, 98, 0]);
        assert_eq!(text(&"x".repeat(5000))[UNICODE_MAX - 1], 0);
    }

    #[test]
    fn sem_a_nvidia_falha_sem_derrubar() {
        // No CI não há placa NVIDIA: a DLL não existe, e o resto do app segue.
        if Library::open().is_err() {
            assert!(prefer_dxgi("ashtar-teste.exe", "Teste").is_err());
        }
        assert!(!uses_opengl(std::process::id()));
    }

    #[test]
    #[ignore = "precisa de uma placa NVIDIA; cria o perfil \"Ashtar: Teste\" no driver"]
    fn liga_a_opcao_num_perfil_de_teste() {
        let first = prefer_dxgi("ashtar-teste.exe", "Teste");
        println!("{first:?}");
        assert!(first.is_ok());
        assert_eq!(
            prefer_dxgi("ashtar-teste.exe", "Teste"),
            Ok(Outcome::AlreadyOn)
        );
    }
}
