//! Job Object de Windows: agrupa un proceso y todos sus descendientes.
//! Con `KILL_ON_JOB_CLOSE`, cerrar el último handle del job mata a todo el
//! grupo (hijo, nietos, `node`, MCP, `git`), incluso si la app muere sin
//! limpiar. Todo el `unsafe` de las llamadas a la API de Windows está acá.

use std::ffi::c_void;
use std::mem::size_of;
use std::os::windows::io::RawHandle;
use std::ptr::null;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};

/// Dueño del HANDLE del job. Al soltarlo (`Drop`) se cierra el handle y
/// Windows mata a todos los procesos del job.
pub struct Job(HANDLE);

// SAFETY: un HANDLE de kernel es un número que identifica un objeto del
// sistema; las llamadas que usamos (asignar, consultar, cerrar) son seguras
// desde cualquier hilo. No hay memoria compartida detrás del puntero.
unsafe impl Send for Job {}
// SAFETY: idem; no se muta estado de Rust a través de `&Job`.
unsafe impl Sync for Job {}

impl Job {
    /// Crea un job anónimo que mata a sus procesos al cerrarse.
    pub fn new() -> Result<Job, String> {
        // SAFETY: atributos y nombre nulos son válidos (job anónimo, sin herencia).
        let handle = unsafe { CreateJobObjectW(null(), null()) };
        if handle.is_null() {
            return Err(format!(
                "no se pudo crear el job: {}",
                std::io::Error::last_os_error()
            ));
        }
        // Desde acá el `Drop` cierra el handle si algo falla.
        let job = Job(handle);
        // SAFETY: es una struct de solo números; cero significa "sin límite".
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `job.0` es un job vivo y el puntero y el tamaño son los de `info`.
        let ok = unsafe {
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&raw const info).cast::<c_void>(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if ok == 0 {
            return Err(format!(
                "no se pudo configurar el job: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(job)
    }

    /// Mete al proceso dueño de `process` (y sus futuros hijos) en el job.
    /// El handle lo presta portable-pty (o `std::process::Child`): no se cierra acá.
    pub fn assign_handle(&self, process: RawHandle) -> Result<(), String> {
        // SAFETY: `self.0` es un job vivo. `process` es el handle del `Child`,
        // que sigue vivo durante la llamada porque el llamador lo tiene
        // prestado; una falla (handle inválido, proceso terminado) se
        // informa por el valor de retorno.
        let ok = unsafe { AssignProcessToJobObject(self.0, process.cast()) };
        if ok == 0 {
            return Err(format!(
                "no se pudo asignar el proceso al job: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(())
    }

    /// PIDs de todos los procesos vivos del job (solo para tests).
    #[cfg(test)]
    pub fn process_ids(&self) -> Result<Vec<u32>, String> {
        use windows_sys::Win32::System::JobObjects::{
            JOBOBJECT_BASIC_PROCESS_ID_LIST, JobObjectBasicProcessIdList, QueryInformationJobObject,
        };
        // Cabecera (hasta el arreglo de PIDs) + hasta 63 PIDs.
        let mut buf = vec![0usize; 64];
        // SAFETY: el buffer es de `usize`, alineado para la struct, y su
        // tamaño en bytes se pasa tal cual.
        let ok = unsafe {
            QueryInformationJobObject(
                self.0,
                JobObjectBasicProcessIdList,
                buf.as_mut_ptr().cast::<c_void>(),
                (buf.len() * size_of::<usize>()) as u32,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(format!(
                "no se pudo consultar el job: {}",
                std::io::Error::last_os_error()
            ));
        }
        // SAFETY: el buffer mide más que la cabecera y Windows la llenó.
        let head =
            unsafe { std::ptr::read(buf.as_ptr().cast::<JOBOBJECT_BASIC_PROCESS_ID_LIST>()) };
        let first = std::mem::offset_of!(JOBOBJECT_BASIC_PROCESS_ID_LIST, ProcessIdList)
            / size_of::<usize>();
        let n = (head.NumberOfProcessIdsInList as usize).min(buf.len() - first);
        Ok(buf[first..first + n].iter().map(|&p| p as u32).collect())
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: somos los únicos dueños del handle; cerrarlo mata el árbol.
        unsafe { CloseHandle(self.0) };
    }
}

/// ¿Sigue vivo el proceso `pid`? (solo para tests)
#[cfg(test)]
pub fn process_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::STILL_ACTIVE;
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    // SAFETY: sin punteros de entrada; null si el proceso ya no existe.
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if h.is_null() {
        return false;
    }
    let mut code = 0u32;
    // SAFETY: `h` es válido y `code` es un u32 escribible.
    let ok = unsafe { GetExitCodeProcess(h, &mut code) };
    // SAFETY: `h` lo abrimos arriba.
    unsafe { CloseHandle(h) };
    ok != 0 && code == STILL_ACTIVE as u32
}

/// Reintenta `f` hasta 5 s (sin sleeps fijos atados a un resultado).
#[cfg(test)]
pub fn wait_until(mut f: impl FnMut() -> bool) -> bool {
    use std::time::{Duration, Instant};
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    f()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::io::AsRawHandle;
    use std::process::{Command, Stdio};

    fn ping() -> std::process::Child {
        Command::new("ping")
            .args(["-n", "30", "127.0.0.1"])
            .stdout(Stdio::null())
            .spawn()
            .expect("lanzar ping")
    }

    #[test]
    fn soltar_el_job_mata_al_proceso() {
        let mut child = ping();
        let job = Job::new().unwrap();
        job.assign_handle(child.as_raw_handle()).unwrap();
        assert!(job.process_ids().unwrap().contains(&child.id()));
        assert!(process_alive(child.id()));
        drop(job);
        assert!(wait_until(|| !process_alive(child.id())), "ping vivo");
        let _ = child.wait();
    }

    #[test]
    fn mientras_el_job_vive_el_proceso_sigue_vivo() {
        let mut child = ping();
        let job = Job::new().unwrap();
        job.assign_handle(child.as_raw_handle()).unwrap();
        assert!(process_alive(child.id()));
        assert_eq!(job.process_ids().unwrap(), [child.id()]);
        drop(job);
        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn handle_nulo_da_error() {
        let job = Job::new().unwrap();
        let err = job.assign_handle(std::ptr::null_mut()).unwrap_err();
        assert!(err.contains("no se pudo asignar"), "{err}");
    }

    #[test]
    fn proceso_ya_terminado_da_error() {
        let mut child = ping();
        let h = child.as_raw_handle();
        child.kill().unwrap();
        child.wait().unwrap();
        // El handle de `child` sigue abierto pero el proceso ya terminó.
        let job = Job::new().unwrap();
        assert!(job.assign_handle(h).is_err());
    }
}
