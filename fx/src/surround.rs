use crate::Effect;

/// Segundos que tarda el sonido en recorrer el radio de una cabeza media.
const HEAD: f32 = 0.0875 / 343.0;
const MAX_DELAY: usize = 256;
/// Ángulo de cada altavoz, en grados hacia la derecha, en el orden de las entradas.
const SPEAKERS: [Option<f32>; 8] = [
    Some(-30.0),
    Some(30.0),
    Some(0.0),
    None, // El subgrave no tiene dirección.
    Some(-145.0),
    Some(145.0),
    Some(-90.0),
    Some(90.0),
];
/// Deja margen para la suma de los ocho canales.
const LEVEL: f32 = 0.6;

/// Camino de un altavoz a un oído: retardo y sombra de la cabeza (modelo esférico de
/// Brown y Duda), más el apagado de agudos que da el pabellón a lo que viene de atrás.
#[derive(Clone, Copy, Default)]
struct Path {
    delay: f32,
    b: [f32; 2],
    a: f32,
    /// 1 si no hay apagado.
    back: f32,
    x1: f32,
    y1: f32,
    low: f32,
}

impl Path {
    /// `incidence` es el ángulo entre el altavoz y el eje del oído, de 0 a 180.
    fn new(incidence: f32, behind: bool, rate: f32) -> Self {
        let w = 1.0 / (HEAD * rate);
        let alpha = 1.05 + 0.95 * (incidence * 180.0 / 150.0).to_radians().cos();
        let angle = incidence.to_radians();
        let half = std::f32::consts::FRAC_PI_2;
        let delay = if angle < half { 1.0 - angle.cos() } else { 1.0 + angle - half };
        Self {
            delay: delay * HEAD * rate,
            b: [(alpha + w) / (1.0 + w), (w - alpha) / (1.0 + w)],
            a: (w - 1.0) / (1.0 + w),
            back: if behind { 0.6 } else { 1.0 },
            ..Self::default()
        }
    }

    fn run(&mut self, line: &[f32; MAX_DELAY], position: usize, corner: f32) -> f32 {
        let whole = self.delay as usize;
        let part = self.delay - whole as f32;
        let at = |d: usize| line[(position + MAX_DELAY - d) % MAX_DELAY];
        let x = at(whole) * (1.0 - part) + at(whole + 1) * part;
        let y = self.b[0] * x + self.b[1] * self.x1 + self.a * self.y1;
        (self.x1, self.y1) = (x, y);
        self.low += (y - self.low) * corner;
        self.low + (y - self.low) * self.back
    }
}

/// Convierte 7.1 en dos canales con pistas de dirección para auriculares.
pub struct Surround {
    lines: [[f32; MAX_DELAY]; 8],
    paths: [[Path; 2]; 8],
    position: usize,
    corner: f32,
}

impl Effect for Surround {
    const LABEL: &'static str = "nova_surround";
    const INPUTS: &'static [&'static str] = &["FL", "FR", "FC", "LFE", "RL", "RR", "SL", "SR"];
    const OUTPUTS: &'static [&'static str] = &["Out L", "Out R"];
    const CONTROLS: &'static [&'static str] = &[];

    fn new(rate: f32) -> Self {
        let paths = SPEAKERS.map(|speaker| {
            let angle = speaker.unwrap_or(0.0);
            // El oído izquierdo mira a -90° y el derecho a 90°.
            [-90.0f32, 90.0].map(|ear| {
                let apart = (angle - ear).abs();
                Path::new(apart.min(360.0 - apart), angle.abs() > 90.0, rate)
            })
        });
        Self {
            lines: [[0.0; MAX_DELAY]; 8],
            paths,
            position: 0,
            corner: 1.0 - (-std::f32::consts::TAU * 4000.0 / rate).exp(),
        }
    }

    fn run(&mut self, inputs: &[&[f32]], outputs: &mut [&mut [f32]], _: &[f32]) {
        for i in 0..inputs[0].len() {
            self.position = (self.position + 1) % MAX_DELAY;
            let mut out = [0.0; 2];
            for (s, input) in inputs.iter().enumerate() {
                self.lines[s][self.position] = input[i];
                if SPEAKERS[s].is_none() {
                    out.iter_mut().for_each(|o| *o += input[i] * 0.7);
                    continue;
                }
                for (o, path) in out.iter_mut().zip(&mut self.paths[s]) {
                    *o += path.run(&self.lines[s], self.position, self.corner);
                }
            }
            outputs[0][i] = out[0] * LEVEL;
            outputs[1][i] = out[1] * LEVEL;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Respuesta a un impulso por un altavoz: energía y centro temporal de cada oído.
    fn impulse(speaker: usize) -> [(f32, f32); 2] {
        let mut x = vec![vec![0.0f32; 512]; 8];
        x[speaker][0] = 1.0;
        let inputs: Vec<&[f32]> = x.iter().map(Vec::as_slice).collect();
        let (mut l, mut r) = (vec![0.0; 512], vec![0.0; 512]);
        Surround::new(48000.0).run(&inputs, &mut [&mut l, &mut r], &[]);
        [l, r].map(|y| {
            let energy: f32 = y.iter().map(|v| v * v).sum();
            (energy, y.iter().enumerate().map(|(i, v)| i as f32 * v * v).sum::<f32>() / energy)
        })
    }

    #[test]
    fn el_oido_cercano_oye_antes_y_mas_fuerte() {
        for (left, right) in [(0, 1), (4, 5), (6, 7)] {
            let [l, r] = impulse(left);
            assert!(l.0 > r.0 * 1.5 && l.1 + 5.0 < r.1, "{left}: {l:?} {r:?}");
            // Los lados son simétricos.
            let [ml, mr] = impulse(right);
            assert!((ml.0 - r.0).abs() < 1e-4 && (mr.0 - l.0).abs() < 1e-4);
        }
        let [l, r] = impulse(2);
        assert_eq!(l, r);
    }

    #[test]
    fn lo_de_atras_suena_mas_apagado_que_lo_de_delante() {
        let total = |s| impulse(s).iter().map(|e| e.0).sum::<f32>();
        assert!(total(4) < total(0) * 0.9);
    }
}
