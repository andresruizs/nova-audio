use crate::Effect;

/// Segundos que sigue abierta desde que el sonido baja del umbral.
const HOLD: f32 = 0.2;
const ATTACK: f32 = 0.005;
const RELEASE: f32 = 0.1;
/// Se cierra 3 dB por debajo de donde se abre, para no dudar en el límite.
const HYSTERESIS: f32 = 0.708;

/// Puerta de ruido: calla el micro por debajo de un umbral (amplitud; 0 la desactiva).
pub struct Gate {
    envelope: f32,
    /// Muestras que le quedan abierta.
    hold: f32,
    gain: f32,
    rate: f32,
}

impl Effect for Gate {
    const LABEL: &'static str = "nova_gate";
    const INPUTS: &'static [&'static str] = &["In"];
    const OUTPUTS: &'static [&'static str] = &["Out"];
    const CONTROLS: &'static [&'static str] = &["Threshold"];

    fn new(rate: f32) -> Self {
        Self { envelope: 0.0, hold: 0.0, gain: 1.0, rate }
    }

    fn run(&mut self, inputs: &[&[f32]], outputs: &mut [&mut [f32]], controls: &[f32]) {
        let threshold = controls[0];
        let decay = (-1.0 / (0.02 * self.rate)).exp();
        let (attack, release) = (1.0 / (ATTACK * self.rate), 1.0 / (RELEASE * self.rate));
        for (x, y) in inputs[0].iter().zip(outputs[0].iter_mut()) {
            self.envelope = x.abs().max(self.envelope * decay);
            let limit = if self.hold > 0.0 { threshold * HYSTERESIS } else { threshold };
            if self.envelope >= limit {
                self.hold = HOLD * self.rate;
            } else {
                self.hold = (self.hold - 1.0).max(0.0);
            }
            let step = if self.hold > 0.0 { attack } else { -release };
            self.gain = (self.gain + step).clamp(0.0, 1.0);
            *y = x * self.gain;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn last(g: &mut Gate, level: f32, seconds: f32, threshold: f32) -> f32 {
        let x = vec![level; (48000.0 * seconds) as usize];
        let mut y = vec![0.0; x.len()];
        g.run(&[&x], &mut [&mut y], &[threshold]);
        y[y.len() - 1]
    }

    #[test]
    fn abre_aguanta_y_cierra() {
        let mut g = Gate::new(48000.0);
        assert_eq!(last(&mut g, 0.01, 1.0, 0.1), 0.0);
        assert_eq!(last(&mut g, 0.2, 0.05, 0.1), 0.2);
        // Entre el umbral de cierre y el de apertura sigue abierta.
        assert_eq!(last(&mut g, 0.08, 1.0, 0.1), 0.08);
        // Las pausas cortas no la cierran.
        assert_eq!(last(&mut g, 0.01, 0.15, 0.1), 0.01);
        assert_eq!(last(&mut g, 0.01, 1.0, 0.1), 0.0);
        assert_eq!(last(&mut g, 0.01, 0.1, 0.0), 0.01);
    }
}
