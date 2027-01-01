// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/rx/rx_sx1280.c
//! Die Kette von Zugriffen im Interrupt: Jeder Schritt startet eine Übertragung,
//! der nächste folgt, wenn sie fertig und BUSY wieder 0 ist. Kein Schritt wartet.

use crate::{Bus, Edge, Link, Op, Reason, Sx1280, PACKET};

// Befehle. C: `sx1280Commands_e`, src/main/drivers/rx/rx_sx1280.h:257
const RADIO_GET_IRQSTATUS: u8 = 0x15;
const RADIO_GET_RXBUFFERSTATUS: u8 = 0x17;
const RADIO_WRITE_BUFFER: u8 = 0x1A;
const RADIO_READ_BUFFER: u8 = 0x1B;
const RADIO_GET_PACKETSTATUS: u8 = 0x1D;
const RADIO_SET_RX: u8 = 0x82;
const RADIO_SET_TX: u8 = 0x83;
const RADIO_SET_RFFREQUENCY: u8 = 0x86;
const RADIO_CLR_IRQSTATUS: u8 = 0x97;

// IRQ-Masken. C: `sx1280IrqMasks_e`, src/main/drivers/rx/rx_sx1280.h:296
const IRQ_TX_DONE: u16 = 0x0001;
const IRQ_RX_DONE: u16 = 0x0002;
const IRQ_SYNCWORD_VALID: u16 = 0x0004;
const IRQ_SYNCWORD_ERROR: u16 = 0x0008;
const IRQ_CRC_ERROR: u16 = 0x0040;

/// C: `SX1280_BUSY_TIMEOUT_US`, src/main/drivers/rx/rx_sx1280.c:71
const BUSY_TIMEOUT_US: u32 = 1000;

/// Grösster Zugriff der Kette: Befehl plus Adresse plus acht Datenbytes.
/// C: Puffer in `sx1280DoReadBuffer`, src/main/drivers/rx/rx_sx1280.c:772
const CHAIN_MAX: usize = 3 + PACKET;

impl<B: Bus> Link<Sx1280<B>> {
    /// Steigende Flanke an DIO1. Setzt immer die Interruptzeit; startet eine neue
    /// Kette nur, wenn keine läuft und keine Übertragung auf dem SPI steht.
    /// C: `rxSpiExtiHandler` mit `sx1280ISR`, src/main/drivers/rx/rx_spi.c:76 und
    /// src/main/drivers/rx/rx_sx1280.c:630
    pub fn on_dio(&mut self) {
        let now = self.hw.bus.micros();
        self.hw.dio_us = now;
        // C: `sx1280MarkBusy` schlägt fehl, solange `sx1280Processing` steht. Steht
        // noch eine Übertragung auf dem SPI, hängt C den Vorgang an die Warteschlange
        // des Busses; hier tut die Flanke dann nichts weiter.
        if self.hw.since.is_some() || self.hw.running.is_some() {
            return;
        }
        self.hw.since = Some(now);
        self.go(Op::GetIrq);
    }

    /// Fallende Flanke an BUSY: den wartenden Schritt ausführen.
    /// C: die Funktion in `busyIntContext` über `sx1280SetBusyFn`,
    /// src/main/drivers/rx/rx_sx1280.c:137
    pub fn on_busy(&mut self) {
        let Some(op) = self.hw.waiting.take() else {
            return;
        };
        // C: `sx1280ClearBusyFn` am Anfang jeder wartenden Funktion
        self.hw.bus.watch_busy(false);
        self.exec(op);
    }

    /// Eine Übertragung ist fertig; `rx` ist die Antwort des Bausteins.
    /// C: die Rückrufe der `busSegment_t`, src/main/drivers/rx/rx_sx1280.c:662 bis 997
    pub fn on_transfer(&mut self, rx: &[u8]) {
        let Some(op) = self.hw.running else {
            return;
        };
        // Kürzer als das Gesendete: nichts tun. C liesse hinter dem Puffer lesen.
        let sent = match op {
            Op::GetIrq
            | Op::GetAddress
            | Op::GetStats
            | Op::SetFrequency
            | Op::Receive
            | Op::Transmit => 4,
            Op::ClearIrq => 3,
            Op::ReadPacket => CHAIN_MAX,
            Op::WriteTelemetry => 2 + PACKET,
        };
        if rx.len() < sent {
            return;
        }
        self.hw.running = None;
        match op {
            // C: `sx1280IrqStatusRead`, src/main/drivers/rx/rx_sx1280.c:662
            Op::GetIrq => {
                let irq = (u16::from(rx.get(2).copied().unwrap_or(0)) << 8)
                    | u16::from(rx.get(3).copied().unwrap_or(0));
                self.hw.reason = if irq & IRQ_TX_DONE != 0 {
                    Reason::Other
                } else if irq & IRQ_RX_DONE != 0 {
                    // Bei FLRC früh ablehnen, wenn Prüfsumme oder Synchronwort falsch
                    // sind oder das Synchronwort nicht gültig ist.
                    if self.hw.flrc
                        && (irq & (IRQ_CRC_ERROR | IRQ_SYNCWORD_ERROR) != 0
                            || irq & IRQ_SYNCWORD_VALID == 0)
                    {
                        Reason::Broken
                    } else {
                        Reason::Received
                    }
                } else {
                    Reason::Other
                };
                self.go(Op::ClearIrq);
            }
            // C: `sx1280IrqCmdComplete` mit `sx1280ProcessIrq`,
            // src/main/drivers/rx/rx_sx1280.c:711 und :724
            Op::ClearIrq => match self.hw.reason {
                // Nur bei FLRC: nichts tun, der Timer bricht die Kette ab.
                Reason::Broken => {}
                Reason::Received => self.go(Op::GetAddress),
                Reason::Other => self.go(Op::Receive),
            },
            // C: `sx1280GotFIFOAddr`, src/main/drivers/rx/rx_sx1280.c:759
            Op::GetAddress => {
                self.hw.address = rx.get(3).copied().unwrap_or(0);
                self.go(Op::ReadPacket);
            }
            // C: `sx1280ReadBufferComplete`, src/main/drivers/rx/rx_sx1280.c:796
            Op::ReadPacket => {
                if let Some(data) = rx.get(3..CHAIN_MAX) {
                    self.hw.packet.copy_from_slice(data);
                }
                self.go(Op::GetStats);
            }
            // C: `sx1280GetStatsCmdComplete` mit `sx1280IsFhssReq`,
            // src/main/drivers/rx/rx_sx1280.c:826 und :858
            Op::GetStats => {
                self.hw.status = [
                    rx.get(2).copied().unwrap_or(0),
                    rx.get(3).copied().unwrap_or(0),
                ];
                let packet = self.hw.packet;
                let dio_us = self.hw.dio_us;
                self.packet(&packet, dio_us);
                if self.hop_due() {
                    // Bis zum Senden stehen bleiben: auch dieser BUSY-Warte kann
                    // vom Timer abgebrochen werden.
                    self.hw.hop_pending = true;
                    self.go(Op::SetFrequency);
                } else {
                    self.weiter();
                }
            }
            // C: `sx1280SetFreqCmdComplete`, src/main/drivers/rx/rx_sx1280.c:899
            Op::SetFrequency => {
                self.hw.hop_pending = false;
                self.weiter();
            }
            // C: `sx1280StartReceivingDMA` mit `sx1280EnableIRQs`,
            // src/main/drivers/rx/rx_sx1280.c:924 und :943
            Op::Receive => self.ende(),
            // C: `sx1280TelemetryComplete`, src/main/drivers/rx/rx_sx1280.c:978
            Op::WriteTelemetry => self.go(Op::Transmit),
            // C: `sx1280StartTransmittingDMA` mit `sx1280EnableIRQs`,
            // src/main/drivers/rx/rx_sx1280.c:987 und :943
            Op::Transmit => self.ende(),
        }
    }

    /// Überlauf des Timers: erst die Arbeit der Flanke, dann die des Bausteins.
    /// C: `expressLrsOnTimerUpdate` mit `sx1280HandleFromTick` und `sx1280HandleFromTock`,
    /// src/main/drivers/rx/expresslrs_driver.c:128 und src/main/drivers/rx/rx_sx1280.c:172 und :839
    pub fn on_overflow(&mut self) {
        match self.on_timer() {
            Edge::Tick => {
                // Kein Schritt darf so lange dauern; sonst bricht der Timer die
                // Kette brutal ab. Eine laufende Übertragung bleibt dabei stehen.
                if let Some(since) = self.hw.since {
                    if self.hw.bus.micros().wrapping_sub(since) as i32 > BUSY_TIMEOUT_US as i32 {
                        self.hw.waiting = None;
                        self.hw.bus.watch_busy(false);
                        self.enable_exti();
                    }
                }
            }
            Edge::Tock => {
                // Zuerst die Sprungfrage stellen: sie hat Nebenwirkungen (schaltet
                // den Kanal weiter). Ein offener Wechsel bleibt stehen, bis das
                // Frequenzkommando gesendet ist, und wird hier jeder Tock wiederholt.
                let due = self.hop_due();
                if due || self.hw.hop_pending {
                    self.hw.hop_pending = true;
                    // Solange eine Kette läuft oder eine Übertragung steht, startet
                    // nichts Neues; der nächste Tock holt den Wechsel nach.
                    if self.hw.since.is_none() && self.hw.running.is_none() {
                        self.hw.since = Some(self.hw.bus.micros());
                        self.go(Op::SetFrequency);
                    }
                }
            }
        }
    }

    /// Nächsten Schritt starten, sobald BUSY 0 ist.
    /// C: `sx1280SetBusyFn`, src/main/drivers/rx/rx_sx1280.c:137
    fn go(&mut self, op: Op) {
        if self.hw.bus.busy() {
            self.hw.waiting = Some(op);
            self.hw.bus.watch_busy(true);
        } else {
            self.hw.bus.watch_busy(false);
            self.exec(op);
        }
    }

    /// Eine Übertragung starten; die Antwort kommt in `on_transfer`.
    /// C: die Funktionen `sx1280IrqGetStatus` bis `sx1280StartTransmittingDMA` mit
    /// `spiSequence`, src/main/drivers/rx/rx_sx1280.c:642 bis 997
    fn exec(&mut self, op: Op) {
        self.hw.running = Some(op);
        let mut bytes = [0u8; CHAIN_MAX];
        let len = match op {
            Op::GetIrq => {
                bytes[0] = RADIO_GET_IRQSTATUS;
                4
            }
            Op::ClearIrq => {
                // C: `SX1280_IRQ_RADIO_ALL` = 0xFFFF
                bytes[0] = RADIO_CLR_IRQSTATUS;
                bytes[1] = 0xFF;
                bytes[2] = 0xFF;
                3
            }
            Op::GetAddress => {
                bytes[0] = RADIO_GET_RXBUFFERSTATUS;
                4
            }
            Op::ReadPacket => {
                bytes[0] = RADIO_READ_BUFFER;
                bytes[1] = self.hw.address;
                CHAIN_MAX
            }
            Op::GetStats => {
                bytes[0] = RADIO_GET_PACKETSTATUS;
                4
            }
            Op::SetFrequency => {
                bytes[0] = RADIO_SET_RFFREQUENCY;
                bytes[1] = (self.freq >> 16) as u8;
                bytes[2] = (self.freq >> 8) as u8;
                bytes[3] = self.freq as u8;
                4
            }
            Op::Receive => {
                // periodBase = 1 ms, kein Timeout
                bytes[0] = RADIO_SET_RX;
                bytes[2] = 0xFF;
                bytes[3] = 0xFF;
                4
            }
            Op::WriteTelemetry => {
                bytes[0] = RADIO_WRITE_BUFFER;
                bytes[2..2 + PACKET].copy_from_slice(&self.hw.telemetry);
                2 + PACKET
            }
            Op::Transmit => {
                bytes[0] = RADIO_SET_TX;
                bytes[2] = 0xFF;
                bytes[3] = 0xFF;
                4
            }
        };
        self.hw.bus.start(&bytes[..len]);
    }

    /// Nach dem Frequenzkommando: Telemetrie senden oder wieder empfangen.
    /// C: `sx1280SetFreqComplete`, src/main/drivers/rx/rx_sx1280.c:907
    fn weiter(&mut self) {
        if self.telemetry_due() {
            let telemetry = self.telemetry();
            self.hw.telemetry = telemetry;
            self.go(Op::WriteTelemetry);
        } else {
            self.go(Op::Receive);
        }
    }

    /// Kette beenden: einen offenen Frequenzwechsel nachholen oder wieder auf den
    /// Interrupt warten. C: `sx1280EnableIRQs`, src/main/drivers/rx/rx_sx1280.c:943
    fn ende(&mut self) {
        if self.hw.hop_pending {
            self.go(Op::SetFrequency);
        } else {
            self.enable_exti();
        }
    }

    /// Wieder auf die steigende Flanke an DIO1 warten.
    /// C: `sx1280EnableExti` mit `rxSpiEnableExti`, src/main/drivers/rx/rx_sx1280.c:163
    /// und src/main/drivers/rx/rx_spi.c:128: `rxSpiExtiInit` ruft den Handler sofort,
    /// wenn der Pin schon 1 ist.
    fn enable_exti(&mut self) {
        // C: `sx1280MarkFree`
        self.hw.since = None;
        if self.hw.bus.listen() {
            self.on_dio();
        }
    }
}
