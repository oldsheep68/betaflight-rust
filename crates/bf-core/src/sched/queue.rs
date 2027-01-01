// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/scheduler/scheduler.c

/// Prioritäts-Warteschlange der Tasks.
///
/// C: `taskQueueArray`, `taskQueuePos`, `taskQueueSize` in
/// src/main/scheduler/scheduler.c. Die C-Version hält zusätzlich ein
/// NULL-Sentinel hinter dem letzten Eintrag; hier ersetzt `len` diese
/// Garantie, `ids` wird mit Nullen vorbelegt.
///
/// Die Einträge sind nach fallender Priorität sortiert; gleich
/// priorisierte Tasks bleiben in Einfüge-Reihenfolge.
pub struct Queue<const N: usize> {
    ids: [u8; N],
    len: usize,
    pos: usize,
}

impl<const N: usize> Queue<N> {
    /// C: src/main/scheduler/scheduler.c:137 (`queueClear`).
    pub fn new() -> Self {
        Self {
            ids: [0; N],
            len: 0,
            pos: 0,
        }
    }

    /// C: src/main/scheduler/scheduler.c:137 (`queueClear`).
    pub fn clear(&mut self) {
        self.ids = [0; N];
        self.pos = 0;
        self.len = 0;
    }

    /// C: src/main/scheduler/scheduler.c:145 (`queueContains`).
    pub fn contains(&self, id: u8) -> bool {
        self.ids[..self.len].contains(&id)
    }

    /// C: src/main/scheduler/scheduler.c:156 (`queueAdd`).
    ///
    /// Fügt `id` vor dem ersten Task mit kleinerer Priorität ein.
    /// `priority_of` liefert die Priorität eines bereits eingetragenen
    /// Tasks; unbekannte Einträge gelten nicht als kleiner.
    pub fn add<F>(&mut self, id: u8, priority: i8, priority_of: F) -> bool
    where
        F: Fn(u8) -> Option<i8>,
    {
        if self.len >= N || self.contains(id) {
            return false;
        }
        for ii in 0..=self.len {
            if ii == self.len
                || self
                    .ids
                    .get(ii)
                    .and_then(|existing| priority_of(*existing))
                    .is_some_and(|existing_priority| existing_priority < priority)
            {
                // `memmove(&taskQueueArray[ii+1], &taskQueueArray[ii],
                // sizeof(task) * (taskQueueSize - ii))`
                self.ids.copy_within(ii..self.len, ii + 1);
                if let Some(slot) = self.ids.get_mut(ii) {
                    *slot = id;
                }
                self.len += 1;
                return true;
            }
        }
        false
    }

    /// C: src/main/scheduler/scheduler.c:175 (`queueRemove`).
    pub fn remove(&mut self, id: u8) -> bool {
        for ii in 0..self.len {
            if self.ids.get(ii) == Some(&id) {
                // `memmove(&taskQueueArray[ii], &taskQueueArray[ii+1],
                // sizeof(task) * (taskQueueSize - ii))`
                let old_len = self.len;
                self.ids.copy_within(ii + 1..old_len, ii);
                if let Some(slot) = self.ids.get_mut(old_len - 1) {
                    *slot = 0;
                }
                self.len = old_len - 1;
                return true;
            }
        }
        false
    }

    /// C: src/main/scheduler/scheduler.c:187 (`queueFirst`).
    /// Setzt die Position zurück und gibt den ersten Task oder `None`.
    pub fn first(&mut self) -> Option<u8> {
        self.pos = 0;
        if self.len > 0 {
            self.ids.first().copied()
        } else {
            None
        }
    }

    /// C: src/main/scheduler/scheduler.c:195 (`queueNext`).
    /// Gibt den nächsten Task oder `None` am Ende der Warteschlange.
    #[allow(clippy::should_implement_trait)] // Name spiegelt `queueNext`.
    pub fn next(&mut self) -> Option<u8> {
        self.pos = self.pos.saturating_add(1);
        self.ids
            .get(self.pos)
            .filter(|_| self.pos < self.len)
            .copied()
    }

    /// Anzahl eingetragener Tasks (`taskQueueSize`).
    pub fn len(&self) -> usize {
        self.len
    }

    /// Ob die Warteschlange leer ist.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Die eingetragenen Task-IDs in Warteschlangen-Reihenfolge.
    pub fn ids(&self) -> &[u8] {
        &self.ids[..self.len]
    }

    /// Das gesamte Speicherabbild von `taskQueueArray` (Länge `N`).
    /// Einträge hinter `len` sind stets `0`.
    pub fn raw_ids(&self) -> &[u8] {
        &self.ids
    }
}

impl<const N: usize> Default for Queue<N> {
    fn default() -> Self {
        Self::new()
    }
}
