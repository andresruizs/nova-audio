use crate::{Effect, Smooth};

/// Nivel medio que se busca, en dBFS.
const TARGET: f32 = -20.0;
/// Por debajo no se sube: es silencio o ruido de fondo.
const FLOOR: f32 = -55.0;
const MAX_BOOST: f32 = 10.0;
const MAX_CUT: f32 = -18.0;
/// Cuánto puede destacar un golpe sobre el nivel buscado.
const HEADROOM: f32 = 8.0;
/// Techo del limitador (-1 dBFS).
const CEILING: f32 = 0.891;
/// Muestras entre decisiones; la ganancia se interpola.
const BLOCK: usize = 32;

/// Volumen inteligente: acerca lo flojo y lo fuerte a un nivel cómodo.
/// El volumen del canal llega ya aplicado: se le dice cuál es para que no lo compense.
/// Lleva también la ganancia de ChatMix, que va detrás para que no la compense.
pub struct Leveler {
    slow: f32,
    fast: f32,
    /// Paso alto del detector: los graves no deben mandar.
    bass: [f32; 2],
    /// Ganancia en dB del nivelador.
    gain: f32,
    limiter: f32,
    count: usize,
    wet: Smooth,
    trim: Smooth,
    rate: f32,
}

/// Coeficiente de un suavizado exponencial.
fn pole(seconds: f32, rate: f32) -> f32 {
    1.0 - (-1.0 / (seconds * rate)).exp()
}

fn db(power: f32) -> f32 {
    10.0 * power.max(1e-10).log10()
}

impl Effect for Leveler {
    const LABEL: &'static str = "nova_leveler";
    const INPUTS: &'static [&'static str] = &["In L", "In R"];
    const OUTPUTS: &'static [&'static str] = &["Out L", "Out R"];
    const CONTROLS: &'static [&'static str] = &["Enabled", "Gain", "Volume"];

    fn new(rate: f32) -> Self {
        Self {
            slow: 0.0,
            fast: 0.0,
            bass: [0.0; 2],
            gain: 0.0,
            limiter: 1.0,
            count: 0,
            wet: Smooth::new(0.0, rate),
            trim: Smooth::new(1.0, rate),
            rate,
        }
    }

    fn run(&mut self, inputs: &[&[f32]], outputs: &mut [&mut [f32]], controls: &[f32]) {
        let (enabled, trim) = (if controls[0] > 0.5 { 1.0 } else { 0.0 }, controls[1].clamp(0.0, 1.0));
        if enabled == 0.0 && self.wet.is_at(0.0) && trim == 1.0 && self.trim.is_at(1.0) {
            for (i, o) in inputs.iter().zip(outputs) {
                o.copy_from_slice(i);
            }
            return;
        }
        // En silencio total da igual, pero no se puede dividir por cero.
        let undo = controls[2].clamp(0.001, 1.0).recip().powi(2);
        let (slow, fast) = (pole(0.4, self.rate), pole(0.01, self.rate));
        let (bass, release) = (pole(0.0015, self.rate), pole(0.1, self.rate));
        let block = BLOCK as f32 / self.rate;
        let (down, up) = (1.0 - (-block / 0.05).exp(), 1.0 - (-block / 1.5).exp());
        let mut linear = 10f32.powf(self.gain / 20.0);

        for i in 0..inputs[0].len() {
            let x = [inputs[0][i], inputs[1][i]];
            let mut power = 0.0f32;
            for (bass_state, x) in self.bass.iter_mut().zip(x) {
                *bass_state += (x - *bass_state) * bass;
                power = power.max((x - *bass_state).powi(2));
            }
            power *= undo;
            self.slow += (power - self.slow) * slow;
            self.fast += (power - self.fast) * fast;
            self.count += 1;
            if self.count >= BLOCK {
                self.count = 0;
                let (level, burst) = (db(self.slow), db(self.fast));
                if level > FLOOR || burst > FLOOR {
                    let wanted = (TARGET - level).clamp(MAX_CUT, MAX_BOOST).min(TARGET + HEADROOM - burst);
                    let speed = if wanted < self.gain { down } else { up };
                    self.gain += (wanted.max(MAX_CUT) - self.gain) * speed;
                    linear = 10f32.powf(self.gain / 20.0);
                }
            }

            let wet = self.wet.next(enabled);
            let gain = 1.0 + (linear - 1.0) * wet;
            let peak = x[0].abs().max(x[1].abs()) * gain;
            self.limiter += (1.0 - self.limiter) * release;
            if wet > 0.0 && peak * self.limiter > CEILING {
                self.limiter = CEILING / peak;
            }
            let limiter = 1.0 + (self.limiter - 1.0) * wet;
            let total = gain * limiter * self.trim.next(trim);
            outputs[0][i] = x[0] * total;
            outputs[1][i] = x[1] * total;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Nivel de salida en dB de un tono de 1 kHz tras `seconds`, y su pico.
    fn play(l: &mut Leveler, level: f32, seconds: f32, controls: &[f32]) -> (f32, f32) {
        let amplitude = 10f32.powf(level / 20.0) * std::f32::consts::SQRT_2;
        let n = (48000.0 * seconds) as usize;
        let x: Vec<f32> =
            (0..n).map(|i| amplitude * (i as f32 * 1000.0 / 48000.0 * std::f32::consts::TAU).sin()).collect();
        let (mut a, mut b) = (vec![0.0; n], vec![0.0; n]);
        l.run(&[&x, &x], &mut [&mut a, &mut b], controls);
        assert_eq!(a, b);
        let tail = &a[n - 4800..];
        let rms = db(tail.iter().map(|v| v * v).sum::<f32>() / 4800.0);
        (rms, a.iter().fold(0.0, |m, v| m.max(v.abs())))
    }

    #[test]
    fn acerca_lo_flojo_y_lo_fuerte() {
        let on = [1.0, 1.0, 1.0];
        let quiet = play(&mut Leveler::new(48000.0), -30.0, 8.0, &on).0;
        let loud = play(&mut Leveler::new(48000.0), -6.0, 8.0, &on).0;
        assert!((quiet - TARGET).abs() < 1.5, "{quiet}");
        assert!((loud - TARGET).abs() < 1.5, "{loud}");
        // El ruido de fondo no se amplifica.
        let hiss = play(&mut Leveler::new(48000.0), -70.0, 4.0, &on).0;
        assert!((hiss + 70.0).abs() < 0.5, "{hiss}");
    }

    #[test]
    fn no_compensa_el_volumen_del_canal() {
        // -10 dB de volumen sobre un tono de -20 dB.
        let volume = 10f32.powf(-10.0 / 20.0);
        let out = play(&mut Leveler::new(48000.0), -30.0, 8.0, &[1.0, 1.0, volume]).0;
        assert!((out - (TARGET - 10.0)).abs() < 1.5, "{out}");
    }

    #[test]
    fn un_golpe_tras_algo_flojo_no_satura() {
        let mut l = Leveler::new(48000.0);
        play(&mut l, -30.0, 6.0, &[1.0, 1.0, 1.0]);
        let (_, peak) = play(&mut l, -3.1, 1.0, &[1.0, 1.0, 1.0]);
        assert!(peak <= CEILING + 0.001, "{peak}");
    }

    #[test]
    fn apagado_no_toca_nada_y_chatmix_no_se_compensa() {
        let mut l = Leveler::new(48000.0);
        assert!((play(&mut l, -12.0, 1.0, &[0.0, 1.0, 1.0]).0 + 12.0).abs() < 0.01);
        assert!((play(&mut l, -12.0, 1.0, &[0.0, 0.5, 1.0]).0 + 18.02).abs() < 0.05);
        let mut l = Leveler::new(48000.0);
        let half = play(&mut l, -10.0, 6.0, &[1.0, 0.5, 1.0]).0;
        assert!((half - (TARGET - 6.02)).abs() < 1.5, "{half}");
    }
}
