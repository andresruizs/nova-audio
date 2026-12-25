//! Efectos que PipeWire no trae, como complemento LADSPA que carga su `filter-chain`.
//!
//! El código de `run` va en el hilo de audio: no reserva memoria ni bloquea.

mod denoise;
mod equalizer;
mod gate;
mod ladspa;
mod leveler;
mod surround;

pub use denoise::Denoise;
pub use equalizer::Equalizer;
pub use gate::Gate;
pub use ladspa::Effect;
pub use leveler::Leveler;
pub use surround::Surround;

ladspa::export!(Denoise, Leveler, Surround, Equalizer<1>, Equalizer<2>, Gate);

/// Se acerca a un valor en unos milisegundos, para que activar algo no suene a clic.
#[derive(Clone, Copy)]
pub(crate) struct Smooth {
    value: f32,
    step: f32,
}

impl Smooth {
    pub fn new(value: f32, rate: f32) -> Self {
        Self { value, step: 1.0 / (0.02 * rate) }
    }

    pub fn next(&mut self, target: f32) -> f32 {
        self.value += (target - self.value).clamp(-self.step, self.step);
        self.value
    }

    pub fn is_at(&self, value: f32) -> bool {
        self.value == value
    }
}
