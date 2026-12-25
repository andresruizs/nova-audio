//! Decide qué valor toca según las aplicaciones abiertas: el preset de un canal o un ajuste
//! de los auriculares. Lógica pura.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Margen al cerrar, por si el juego se reinicia o cambia de proceso.
pub const GRACE: Duration = Duration::from_secs(3);

pub struct Rule<T> {
    /// Clave de la aplicación, p. ej. `steam:730` o `exe:firefox`.
    pub app: String,
    pub value: T,
}

struct Active {
    rule: usize,
    pids: Vec<i32>,
    closing: Option<Instant>,
}

pub struct Engine<T> {
    /// De mayor a menor prioridad, sin aplicaciones repetidas.
    rules: Vec<Rule<T>>,
    /// Valor habitual según la configuración.
    configured: T,
    /// Valor habitual en esta sesión.
    base: T,
    /// Elegido a mano con una aplicación abierta; dura lo que ella.
    manual: Option<T>,
    active: HashMap<String, Active>,
}

impl<T: Clone + PartialEq> Engine<T> {
    pub fn new(rules: Vec<Rule<T>>, base: T) -> Self {
        Self { rules, configured: base.clone(), base, manual: None, active: HashMap::new() }
    }

    pub fn opened(&mut self, app: &str, pid: i32) {
        let Some(rule) = self.rules.iter().position(|r| r.app == app) else { return };
        let before = self.winner();
        let entry = self
            .active
            .entry(app.to_owned())
            .or_insert(Active { rule, pids: Vec::new(), closing: None });
        entry.closing = None;
        if !entry.pids.contains(&pid) {
            entry.pids.push(pid);
        }
        self.drop_manual_if_changed(before);
    }

    pub fn closed(&mut self, pid: i32, now: Instant) {
        for a in self.active.values_mut() {
            let had = a.pids.contains(&pid);
            a.pids.retain(|p| *p != pid);
            if had && a.pids.is_empty() {
                a.closing = Some(now + GRACE);
            }
        }
    }

    pub fn expire(&mut self, now: Instant) {
        let before = self.winner();
        self.active.retain(|_, a| a.closing.is_none_or(|t| t > now));
        self.drop_manual_if_changed(before);
    }

    pub fn next_expiry(&self) -> Option<Instant> {
        self.active.values().filter_map(|a| a.closing).min()
    }

    fn winner(&self) -> Option<usize> {
        self.active.values().map(|a| a.rule).min()
    }

    fn drop_manual_if_changed(&mut self, before: Option<usize>) {
        if self.winner() != before {
            self.manual = None;
        }
    }

    /// Con una aplicación al mando dura hasta que se cierre; si no, pasa a ser el habitual.
    pub fn set_manual(&mut self, value: T) {
        if self.winner().is_some() {
            self.manual = Some(value);
        } else {
            self.base = value;
        }
    }

    /// Olvida los cambios a mano y vuelve a lo configurado.
    pub fn set_auto(&mut self) {
        self.manual = None;
        self.base.clone_from(&self.configured);
    }

    /// Conserva los cambios a mano de antes de recargar, si aún tienen sentido.
    pub fn inherit(&mut self, old: &Self, exists: impl Fn(&T) -> bool) {
        if old.base != old.configured && exists(&old.base) {
            self.base.clone_from(&old.base);
        }
        if self.app() == old.app() {
            self.manual = old.manual.clone().filter(|p| exists(p));
        }
    }

    /// Aplicación al mando del canal.
    pub fn app(&self) -> Option<&str> {
        self.winner().map(|r| self.rules[r].app.as_str())
    }

    pub fn is_manual(&self) -> bool {
        self.manual.is_some() || (self.winner().is_none() && self.base != self.configured)
    }

    pub fn value(&self) -> &T {
        match (&self.manual, self.winner()) {
            (Some(manual), _) => manual,
            (None, Some(rule)) => &self.rules[rule].value,
            (None, None) => &self.base,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine() -> Engine<String> {
        let rule = |app: &str, preset: &str| Rule { app: app.into(), value: preset.to_owned() };
        Engine::new(vec![rule("steam:730", "pasos"), rule("exe:mpv", "graves")], "plano".into())
    }

    #[test]
    fn aplica_al_abrir_y_revierte_al_cerrar() {
        let (mut e, t) = (engine(), Instant::now());
        e.opened("exe:otra", 1);
        assert_eq!((e.value().as_str(), e.app()), ("plano", None));
        e.opened("steam:730", 2);
        assert_eq!((e.value().as_str(), e.app()), ("pasos", Some("steam:730")));
        e.closed(2, t);
        e.expire(t + GRACE / 2);
        assert_eq!(e.value().as_str(), "pasos");
        e.expire(t + GRACE);
        assert_eq!(e.value().as_str(), "plano");
        assert_eq!(e.next_expiry(), None);
    }

    #[test]
    fn reabrir_durante_el_margen_no_revierte() {
        let (mut e, t) = (engine(), Instant::now());
        e.opened("steam:730", 2);
        e.closed(2, t);
        e.opened("steam:730", 3);
        e.expire(t + GRACE * 2);
        assert_eq!(e.value().as_str(), "pasos");
    }

    #[test]
    fn espera_a_que_cierre_el_ultimo_proceso() {
        let (mut e, t) = (engine(), Instant::now());
        e.opened("steam:730", 2);
        e.opened("steam:730", 3);
        e.closed(2, t);
        assert_eq!(e.next_expiry(), None);
        e.closed(3, t);
        assert_eq!(e.next_expiry(), Some(t + GRACE));
    }

    #[test]
    fn con_varias_apps_gana_la_prioridad_y_luego_la_que_queda() {
        let (mut e, t) = (engine(), Instant::now());
        e.opened("steam:730", 2);
        e.opened("exe:mpv", 3);
        assert_eq!(e.value().as_str(), "pasos");
        e.closed(2, t);
        e.expire(t + GRACE);
        assert_eq!(e.value().as_str(), "graves");
    }

    #[test]
    fn el_cambio_a_mano_dura_hasta_cerrar_la_app() {
        let (mut e, t) = (engine(), Instant::now());
        e.opened("steam:730", 2);
        e.set_manual("voces".into());
        // Otra app con menos prioridad no lo quita.
        e.opened("exe:mpv", 3);
        assert_eq!((e.value().as_str(), e.is_manual()), ("voces", true));
        e.closed(2, t);
        e.expire(t + GRACE);
        assert_eq!((e.value().as_str(), e.is_manual()), ("graves", false));
    }

    #[test]
    fn a_mano_sin_apps_pasa_a_ser_el_habitual() {
        let (mut e, t) = (engine(), Instant::now());
        e.set_manual("voces".into());
        e.opened("steam:730", 2);
        assert_eq!((e.value().as_str(), e.is_manual()), ("pasos", false));
        e.closed(2, t);
        e.expire(t + GRACE);
        assert_eq!((e.value().as_str(), e.is_manual()), ("voces", true));
        e.set_auto();
        assert_eq!((e.value().as_str(), e.is_manual()), ("plano", false));
    }

    #[test]
    fn recargar_conserva_lo_elegido_a_mano() {
        let mut old = engine();
        old.set_manual("voces".into());
        old.opened("steam:730", 2);
        old.set_manual("graves".into());
        let reload = |opened: bool, exists: fn(&String) -> bool| {
            let mut e = engine();
            if opened {
                e.opened("steam:730", 2);
            }
            e.inherit(&old, exists);
            e.value().clone()
        };
        assert_eq!(reload(true, |_| true), "graves");
        assert_eq!(reload(false, |_| true), "voces");
        assert_eq!(reload(true, |_| false), "pasos");
        assert_eq!(reload(false, |_| false), "plano");
    }
}
