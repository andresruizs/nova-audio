//! Presets de otros programas: EqualizerAPO (y AutoEq, que usa su formato) y EasyEffects.

use crate::{Curve, Kind, BANDS};
use serde_json::Value;

struct Band {
    kind: Kind,
    freq: f32,
    gain: f32,
    q: f32,
}

/// Reconoce el formato por el contenido.
pub fn import(text: &str) -> Result<Curve, String> {
    let bands = if text.trim_start().starts_with('{') { easyeffects(text)? } else { equalizer_apo(text)? };
    build(bands)
}

fn build(bands: Vec<Band>) -> Result<Curve, String> {
    // Una banda a 0 dB no hace nada: no merece ocupar sitio.
    let mut bands: Vec<Band> =
        bands.into_iter().filter(|b| b.gain.abs() >= 0.05 || !b.kind.uses_gain()).collect();
    if bands.len() > BANDS {
        return Err(format!("tiene {} bandas activas y el máximo es {BANDS}", bands.len()));
    }
    bands.sort_by(|a, b| a.freq.total_cmp(&b.freq));
    let mut curve = Curve::default();
    for (i, b) in bands.into_iter().enumerate() {
        curve.types[i] = b.kind;
        curve.freqs[i] = b.freq;
        curve.gains[i] = if b.kind.uses_gain() { b.gain } else { 0.0 };
        curve.q[i] = b.q;
    }
    curve.check()?;
    Ok(curve)
}

/// `Filter 1: ON PK Fc 105 Hz Gain 5.5 dB Q 0.70`
fn equalizer_apo(text: &str) -> Result<Vec<Band>, String> {
    let mut bands = Vec::new();
    for line in text.lines() {
        let line = line.trim().trim_start_matches('\u{feff}');
        let Some((head, rest)) = line.split_once(':') else { continue };
        if head.trim() == "GraphicEQ" {
            return Err("GraphicEQ no se puede importar; usa la versión ParametricEQ".into());
        }
        let words: Vec<&str> = rest.split_whitespace().collect();
        if !head.trim_start().starts_with("Filter") || words.first() != Some(&"ON") {
            continue;
        }
        let kind = match words.get(1).copied().unwrap_or_default() {
            "PK" | "PEQ" | "Modal" => Kind::Peak,
            "LS" | "LSC" | "LSQ" => Kind::LowShelf,
            "HS" | "HSC" | "HSQ" => Kind::HighShelf,
            "LP" | "LPQ" => Kind::LowPass,
            "HP" | "HPQ" => Kind::HighPass,
            other => return Err(format!("no se admite el filtro «{other}»: {line}")),
        };
        let number = |key: &str| {
            let i = words.iter().position(|w| *w == key)?;
            words.get(i + 1)?.replace(',', ".").parse::<f32>().ok()
        };
        bands.push(Band {
            kind,
            freq: number("Fc").ok_or_else(|| format!("falta la frecuencia: {line}"))?,
            gain: number("Gain").unwrap_or(0.0),
            q: number("Q").unwrap_or(std::f32::consts::FRAC_1_SQRT_2),
        });
    }
    if bands.is_empty() {
        return Err("no contiene filtros de EqualizerAPO ni un preset de EasyEffects".into());
    }
    Ok(bands)
}

fn easyeffects(text: &str) -> Result<Vec<Band>, String> {
    let root: Value = serde_json::from_str(text).map_err(|e| format!("JSON no válido: {e}"))?;
    let equalizer = ["output", "input"]
        .iter()
        .filter_map(|section| root.get(section)?.as_object())
        .flat_map(|section| section.iter())
        .find(|(name, _)| name.starts_with("equalizer"))
        .map(|(_, value)| value)
        .ok_or("el preset de EasyEffects no tiene ecualizador")?;
    if equalizer.get("split-channels").and_then(Value::as_bool) == Some(true)
        && equalizer.get("left") != equalizer.get("right")
    {
        return Err("usa curvas distintas en cada oído y aquí hay una sola".into());
    }
    let left = equalizer.get("left").and_then(Value::as_object).ok_or("ecualizador sin bandas")?;
    let count = equalizer.get("num-bands").and_then(Value::as_u64).unwrap_or(left.len() as u64);
    let mut bands = Vec::new();
    for i in 0..count {
        let Some(band) = left.get(&format!("band{i}")) else { continue };
        let number = |key: &str| band.get(key).and_then(Value::as_f64).map(|v| v as f32);
        if band.get("mute").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let kind = match band.get("type").and_then(Value::as_str).unwrap_or("Bell") {
            "Off" => continue,
            "Bell" => Kind::Peak,
            "Lo-shelf" => Kind::LowShelf,
            "Hi-shelf" => Kind::HighShelf,
            "Lo-pass" => Kind::LowPass,
            "Hi-pass" => Kind::HighPass,
            other => return Err(format!("no se admite el filtro «{other}» de la banda {}", i + 1)),
        };
        bands.push(Band {
            kind,
            freq: number("frequency").ok_or_else(|| format!("banda {} sin frecuencia", i + 1))?,
            gain: number("gain").unwrap_or(0.0),
            q: number("q").unwrap_or(1.0),
        });
    }
    Ok(bands)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn importa_autoeq() {
        let c = import(
            "Preamp: -6.2 dB\r\nFilter 1: ON LSC Fc 105 Hz Gain 5,5 dB Q 0.70\r\n\
             Filter 2: OFF PK Fc 50 Hz Gain 9 dB Q 1\r\n\
             Filter 3: ON HP Fc 25 Hz\r\nFilter 4: ON PK Fc 3000 Hz Gain -2.0 dB Q 2.5\r\n",
        )
        .unwrap();
        assert_eq!(c.types[..3], [Kind::HighPass, Kind::LowShelf, Kind::Peak]);
        assert_eq!(c.freqs[..3], [25.0, 105.0, 3000.0]);
        assert_eq!(c.gains[..4], [0.0, 5.5, -2.0, 0.0]);
        assert_eq!(c.q[1], 0.7);
    }

    #[test]
    fn importa_easyeffects() {
        let c = import(
            r#"{"output":{"blocklist":[],"equalizer#0":{"num-bands":3,"split-channels":false,"left":{
            "band0":{"type":"Hi-pass","frequency":30,"gain":0,"q":0.7,"mute":false},
            "band1":{"type":"Bell","frequency":100,"gain":4,"q":1.5,"mute":true},
            "band2":{"type":"Hi-shelf","frequency":9000,"gain":-3,"q":0.7}}}}}"#,
        )
        .unwrap();
        assert_eq!((c.types[0], c.freqs[0]), (Kind::HighPass, 30.0));
        assert_eq!((c.types[1], c.gains[1]), (Kind::HighShelf, -3.0));
    }

    #[test]
    fn explica_lo_que_no_puede_importar() {
        let e = |t: &str| import(t).unwrap_err();
        assert!(e("hola").contains("no contiene"));
        assert!(e("{").contains("JSON"));
        assert!(e("{\"output\":{}}").contains("no tiene ecualizador"));
        assert!(e("GraphicEQ: 20 1").contains("ParametricEQ"));
        assert!(e("Filter 1: ON NO Fc 50 Hz").contains("«NO»"));
        let many: String = (1..=11).map(|i| format!("Filter {i}: ON PK Fc {i}00 Hz Gain 1 dB Q 1\n")).collect();
        assert!(e(&many).contains("11 bandas"));
        assert!(e("Filter 1: ON PK Fc 100 Hz Gain 20 dB Q 1").contains("-12 a 12"));
    }
}
