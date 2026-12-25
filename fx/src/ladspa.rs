//! Lo mínimo de la interfaz LADSPA 1.1.

use std::ffi::{c_char, c_int, c_ulong, c_void, CString};
use std::ptr::null;

pub trait Effect: 'static {
    const LABEL: &'static str;
    const INPUTS: &'static [&'static str];
    const OUTPUTS: &'static [&'static str];
    const CONTROLS: &'static [&'static str];

    fn new(rate: f32) -> Self;
    /// Todas las listas miden lo mismo. `controls` sigue el orden de [`Self::CONTROLS`].
    fn run(&mut self, inputs: &[&[f32]], outputs: &mut [&mut [f32]], controls: &[f32]);
}

#[repr(C)]
#[derive(Clone, Copy)]
struct RangeHint {
    hints: c_int,
    lower: f32,
    upper: f32,
}

type Handle = *mut c_void;

#[repr(C)]
pub struct Descriptor {
    unique_id: c_ulong,
    label: *const c_char,
    properties: c_int,
    name: *const c_char,
    maker: *const c_char,
    copyright: *const c_char,
    port_count: c_ulong,
    port_descriptors: *const c_int,
    port_names: *const *const c_char,
    port_range_hints: *const RangeHint,
    implementation_data: *mut c_void,
    instantiate: Option<unsafe extern "C" fn(*const Descriptor, c_ulong) -> Handle>,
    connect_port: Option<unsafe extern "C" fn(Handle, c_ulong, *mut f32)>,
    activate: Option<unsafe extern "C" fn(Handle)>,
    run: Option<unsafe extern "C" fn(Handle, c_ulong)>,
    run_adding: Option<unsafe extern "C" fn(Handle, c_ulong)>,
    set_run_adding_gain: Option<unsafe extern "C" fn(Handle, f32)>,
    deactivate: Option<unsafe extern "C" fn(Handle)>,
    cleanup: Option<unsafe extern "C" fn(Handle)>,
}

const PORT_INPUT: c_int = 1;
const PORT_OUTPUT: c_int = 2;
const PORT_CONTROL: c_int = 4;
const PORT_AUDIO: c_int = 8;
/// La entrada y la salida no pueden ser la misma memoria.
const INPLACE_BROKEN: c_int = 2;
/// Límite de puertos de cada clase, para no reservar memoria en el hilo de audio.
const MAX_PORTS: usize = 64;

struct Instance<E> {
    effect: E,
    ports: Vec<*mut f32>,
}

unsafe extern "C" fn instantiate<E: Effect>(_: *const Descriptor, rate: c_ulong) -> Handle {
    let ports = vec![std::ptr::null_mut(); E::INPUTS.len() + E::OUTPUTS.len() + E::CONTROLS.len()];
    Box::into_raw(Box::new(Instance { effect: E::new(rate as f32), ports })).cast()
}

unsafe extern "C" fn connect_port<E: Effect>(handle: Handle, port: c_ulong, data: *mut f32) {
    // SAFETY: el anfitrión devuelve el puntero que le dio `instantiate`.
    let instance = unsafe { &mut *handle.cast::<Instance<E>>() };
    if let Some(p) = instance.ports.get_mut(port as usize) {
        *p = data;
    }
}

unsafe extern "C" fn run<E: Effect>(handle: Handle, samples: c_ulong) {
    // SAFETY: como en `connect_port`.
    let Instance { effect, ports } = unsafe { &mut *handle.cast::<Instance<E>>() };
    if ports.iter().any(|p| p.is_null()) {
        return;
    }
    let n = samples as usize;
    let (audio, control_ports) = ports.split_at(E::INPUTS.len() + E::OUTPUTS.len());
    let (input_ports, output_ports) = audio.split_at(E::INPUTS.len());
    let mut inputs: [&[f32]; MAX_PORTS] = [&[]; MAX_PORTS];
    let mut outputs: [&mut [f32]; MAX_PORTS] = std::array::from_fn(|_| Default::default());
    let mut controls = [0.0; MAX_PORTS];
    // SAFETY: LADSPA garantiza `samples` valores por puerto de audio y uno por control, y
    // INPLACE_BROKEN, que las salidas no se solapan con las entradas.
    unsafe {
        for (slot, p) in inputs.iter_mut().zip(input_ports) {
            *slot = std::slice::from_raw_parts(*p, n);
        }
        for (slot, p) in outputs.iter_mut().zip(output_ports) {
            *slot = std::slice::from_raw_parts_mut(*p, n);
        }
        for (slot, p) in controls.iter_mut().zip(control_ports) {
            *slot = **p;
        }
    }
    effect.run(
        &inputs[..E::INPUTS.len()],
        &mut outputs[..E::OUTPUTS.len()],
        &controls[..E::CONTROLS.len()],
    );
}

unsafe extern "C" fn cleanup<E: Effect>(handle: Handle) {
    // SAFETY: es la última llamada con este puntero.
    drop(unsafe { Box::from_raw(handle.cast::<Instance<E>>()) });
}

/// El descriptor vive lo que el proceso, como espera el anfitrión.
pub fn descriptor<E: Effect>(unique_id: c_ulong) -> &'static Descriptor {
    let text = |s: &str| CString::new(s).expect("los nombres no llevan nulos").into_raw().cast_const();
    let kinds = [
        (E::INPUTS, PORT_INPUT | PORT_AUDIO),
        (E::OUTPUTS, PORT_OUTPUT | PORT_AUDIO),
        (E::CONTROLS, PORT_INPUT | PORT_CONTROL),
    ];
    let ports: Vec<(&str, c_int)> =
        kinds.iter().flat_map(|(names, kind)| names.iter().map(|n| (*n, *kind))).collect();
    let hint = RangeHint { hints: 0, lower: 0.0, upper: 0.0 };
    Box::leak(Box::new(Descriptor {
        unique_id,
        label: text(E::LABEL),
        properties: INPLACE_BROKEN,
        name: text(E::LABEL),
        maker: text("nova-audio"),
        copyright: null::<c_char>(),
        port_count: ports.len() as c_ulong,
        port_descriptors: ports.iter().map(|p| p.1).collect::<Vec<_>>().leak().as_ptr(),
        port_names: ports.iter().map(|p| text(p.0)).collect::<Vec<_>>().leak().as_ptr(),
        port_range_hints: vec![hint; ports.len()].leak().as_ptr(),
        implementation_data: std::ptr::null_mut(),
        instantiate: Some(instantiate::<E>),
        connect_port: Some(connect_port::<E>),
        activate: None,
        run: Some(run::<E>),
        run_adding: None,
        set_run_adding_gain: None,
        deactivate: None,
        cleanup: Some(cleanup::<E>),
    }))
}

/// Estos punteros solo se leen.
pub struct Shared(pub Vec<&'static Descriptor>);
// SAFETY: los descriptores son inmutables y viven siempre.
unsafe impl Send for Shared {}
// SAFETY: igual que arriba.
unsafe impl Sync for Shared {}

macro_rules! export {
    ($($effect:ty),+) => {
        #[no_mangle]
        pub extern "C" fn ladspa_descriptor(index: std::ffi::c_ulong) -> *const ladspa::Descriptor {
            static ALL: std::sync::OnceLock<ladspa::Shared> = std::sync::OnceLock::new();
            let all = ALL.get_or_init(|| {
                let mut list = Vec::new();
                $(list.push(ladspa::descriptor::<$effect>(0x6e6f_7600 + list.len() as std::ffi::c_ulong));)+
                ladspa::Shared(list)
            });
            all.0.get(index as usize).map_or(std::ptr::null(), |d| *d as *const _)
        }
    };
}
pub(crate) use export;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_anfitrion_puede_usarlos_todos() {
        for i in 0..6 {
            // SAFETY: se sigue el protocolo de LADSPA con memoria propia.
            unsafe {
                let d = &*crate::ladspa_descriptor(i);
                let handle = d.instantiate.unwrap()(d, 48000);
                let mut ports = vec![vec![0.1f32; 256]; d.port_count as usize];
                d.run.unwrap()(handle, 256);
                for (p, data) in ports.iter_mut().enumerate() {
                    d.connect_port.unwrap()(handle, p as c_ulong, data.as_mut_ptr());
                }
                d.run.unwrap()(handle, 256);
                d.run.unwrap()(handle, 0);
                d.cleanup.unwrap()(handle);
                assert!(ports.iter().flatten().all(|v| v.is_finite()));
            }
        }
        assert!(crate::ladspa_descriptor(6).is_null());
    }
}
