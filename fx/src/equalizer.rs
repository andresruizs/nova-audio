use crate::Effect;

const BANDS: usize = 10;
/// Coeficientes de cada banda: b0, b1, b2, a1 y a2, con a0 = 1.
const TERMS: usize = 5;
const CONTROLS: usize = 1 + BANDS * TERMS;

const NAMES: [&str; CONTROLS] = [
    "Preamp",
    "0 b0", "0 b1", "0 b2", "0 a1", "0 a2",
    "1 b0", "1 b1", "1 b2", "1 a1", "1 a2",
    "2 b0", "2 b1", "2 b2", "2 a1", "2 a2",
    "3 b0", "3 b1", "3 b2", "3 a1", "3 a2",
    "4 b0", "4 b1", "4 b2", "4 a1", "4 a2",
    "5 b0", "5 b1", "5 b2", "5 a1", "5 a2",
    "6 b0", "6 b1", "6 b2", "6 a1", "6 a2",
    "7 b0", "7 b1", "7 b2", "7 a1", "7 a2",
    "8 b0", "8 b1", "8 b2", "8 a1", "8 a2",
    "9 b0", "9 b1", "9 b2", "9 a1", "9 a2",
];

/// Segundos que la curva nueva corre en silencio antes de oírse, y lo que dura el fundido.
const SETTLE: f32 = 0.1;
const FADE: f32 = 0.25;

#[derive(Clone, Copy)]
struct Bank<const N: usize> {
    controls: [f32; CONTROLS],
    /// En doble precisión: con graves, la simple añade ruido.
    state: [[[f64; 2]; BANDS]; N],
}

impl<const N: usize> Bank<N> {
    fn new(controls: [f32; CONTROLS]) -> Self {
        Self { controls, state: [[[0.0; 2]; BANDS]; N] }
    }

    fn run(&mut self, channel: usize, x: f32) -> f32 {
        let mut x = f64::from(x) * f64::from(self.controls[0]);
        for (c, s) in self.controls[1..].chunks_exact(TERMS).zip(&mut self.state[channel]) {
            let [b0, b1, b2, a1, a2] = [c[0], c[1], c[2], c[3], c[4]].map(f64::from);
            let y = b0 * x + s[0];
            s[0] = b1 * x - a1 * y + s[1];
            s[1] = b2 * x - a2 * y;
            x = y;
        }
        x as f32
    }

    /// Los números diminutos que quedan tras el silencio son lentos de calcular.
    fn flush(&mut self) {
        for v in self.state.iter_mut().flatten().flatten() {
            if v.abs() < 1e-30 {
                *v = 0.0;
            }
        }
    }
}

/// Ecualizador de 10 bandas. Cambiar un filtro en marcha hace un clic, así que la curva nueva
/// arranca aparte y se funde con la anterior.
pub struct Equalizer<const N: usize> {
    current: Bank<N>,
    /// La curva que entra y las muestras que lleva.
    next: Option<(Bank<N>, u32)>,
    started: bool,
    rate: f32,
}

impl<const N: usize> Equalizer<N> {
    fn process(&mut self, inputs: &[&[f32]], outputs: &mut [&mut [f32]], controls: &[f32]) {
        let mut wanted = [0.0; CONTROLS];
        wanted.copy_from_slice(controls);
        if !self.started {
            self.started = true;
            self.current = Bank::new(wanted);
        } else if self.next.is_none() && self.current.controls != wanted {
            // Un cambio durante un fundido espera a que acabe.
            self.next = Some((Bank::new(wanted), 0));
        }
        let (settle, fade) = (SETTLE * self.rate, FADE * self.rate);
        for i in 0..inputs[0].len() {
            let mix = match &mut self.next {
                Some((_, age)) => {
                    *age += 1;
                    ((*age as f32 - settle) / fade).clamp(0.0, 1.0)
                }
                None => 0.0,
            };
            for channel in 0..N {
                let x = inputs[channel][i];
                let mut y = self.current.run(channel, x);
                if let Some((bank, _)) = &mut self.next {
                    y += (bank.run(channel, x) - y) * mix;
                }
                outputs[channel][i] = y;
            }
            if mix >= 1.0 {
                if let Some((bank, _)) = self.next.take() {
                    self.current = bank;
                }
            }
        }
        self.current.flush();
        if let Some((bank, _)) = &mut self.next {
            bank.flush();
        }
    }
}

macro_rules! variant {
    ($channels:literal, $label:literal, $inputs:expr, $outputs:expr) => {
        impl Effect for Equalizer<$channels> {
            const LABEL: &'static str = $label;
            const INPUTS: &'static [&'static str] = &$inputs;
            const OUTPUTS: &'static [&'static str] = &$outputs;
            const CONTROLS: &'static [&'static str] = &NAMES;

            fn new(rate: f32) -> Self {
                Self { current: Bank::new([0.0; CONTROLS]), next: None, started: false, rate }
            }

            fn run(&mut self, inputs: &[&[f32]], outputs: &mut [&mut [f32]], controls: &[f32]) {
                self.process(inputs, outputs, controls);
            }
        }
    };
}
variant!(1, "nova_eq_mono", ["In"], ["Out"]);
variant!(2, "nova_eq", ["In L", "In R"], ["Out L", "Out R"]);

#[cfg(test)]
mod tests {
    use super::*;

    /// Controles que solo multiplican por `gain`.
    fn flat(gain: f32) -> [f32; CONTROLS] {
        let mut c = [0.0; CONTROLS];
        c[0] = gain;
        (0..BANDS).for_each(|i| c[1 + i * TERMS] = 1.0);
        c
    }

    fn play(e: &mut Equalizer<1>, controls: &[f32], seconds: f32) -> Vec<f32> {
        let x = vec![1.0; (48000.0 * seconds) as usize];
        let mut y = vec![0.0; x.len()];
        for (i, o) in x.chunks(256).zip(y.chunks_mut(256)) {
            e.run(&[i], &mut [o], controls);
        }
        y
    }

    #[test]
    fn cambia_sin_saltos_y_atiende_el_ultimo_cambio() {
        let mut e = Equalizer::<1>::new(48000.0);
        assert!(play(&mut e, &flat(1.0), 0.1).iter().all(|v| *v == 1.0));
        let mut y = play(&mut e, &flat(0.2), 0.2);
        // Otro cambio a mitad del fundido.
        y.extend(play(&mut e, &flat(0.6), 0.8));
        assert!(y.windows(2).all(|w| (w[1] - w[0]).abs() < 0.001));
        assert!((y[y.len() - 1] - 0.6).abs() < 1e-6);
        assert!(e.next.is_none());
    }

    #[test]
    fn filtra_segun_los_coeficientes() {
        // y[n] = x[n] - 0.5·y[n-1]: en continua tiende a 2/3.
        let mut c = flat(1.0);
        c[4] = 0.5;
        let y = play(&mut Equalizer::<1>::new(48000.0), &c, 0.1);
        assert!((y[0] - 1.0).abs() < 1e-6 && (y[1] - 0.5).abs() < 1e-6);
        assert!((y[y.len() - 1] - 2.0 / 3.0).abs() < 1e-6);
    }
}
