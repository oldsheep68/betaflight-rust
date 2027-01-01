// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/max7456.c
//! OSD-Baustein MAX7456 und AT7456E am SPI: Textanzeige im Videobild.
//!
//! Es gibt nur die Vordergrundebene; `max7456LayerSelect` und `max7456LayerCopy` entfallen.
//! Alle Wartezeiten sind begrenzt (F-060), der Sendepuffer wird nicht überlaufen (F-073).

use bf_hal_api::spi::SpiDevice;

// 10 MHz max SPI frequency
const MAX7456_MAX_SPI_CLK_HZ: u32 = 10_000_000;
const MAX7456_INIT_MAX_SPI_CLK_HZ: u32 = 5_000_000;

// VM0 bits
const MAX7456_RESET: u8 = 0x02;
const OSD_ENABLE: u8 = 0x08;

const VIDEO_MODE_PAL: u8 = 0x40;
const VIDEO_MODE_NTSC: u8 = 0x00;
const VIDEO_MODE_MASK: u8 = 0x40;

/// Time to wait for input to stabilize
const VIDEO_SIGNAL_DEBOUNCE_MS: u32 = 100;

// VM1 bits
const BLINK_DUTY_CYCLE_75_25: u8 = 0x03;
const BLINK_TIME_1: u8 = 0x04;

// background mode brightness (percent)
const BACKGROUND_BRIGHTNESS_0: u8 = 0x00;
const BACKGROUND_BRIGHTNESS_28: u8 = 0x04;
const BACKGROUND_BRIGHTNESS_49: u8 = 0x07;

const BACKGROUND_MODE_GRAY: u8 = 0x80;

// STAT register bits
const STAT_PAL: u8 = 0x01;
const STAT_NTSC: u8 = 0x02;
const STAT_LOS: u8 = 0x04;
const STAT_NVR_BUSY: u8 = 0x20;

const MAX7456_SIGNAL_CHECK_INTERVAL_MS: u32 = 1000;
const MAX7456_STALL_CHECK_INTERVAL_MS: u32 = 1000;

// DMM bits
const DMM_AUTO_INC: u8 = 0x01;
const INVERT_PIXEL_COLOR: u8 = 0x08;

/// Special address for terminating incremental write
const END_STRING: u8 = 0xFF;

const MAX7456ADD_READ: u8 = 0x80;
const MAX7456ADD_VM0: u8 = 0x00;
const MAX7456ADD_VM1: u8 = 0x01;
const MAX7456ADD_HOS: u8 = 0x02;
const MAX7456ADD_VOS: u8 = 0x03;
const MAX7456ADD_DMM: u8 = 0x04;
const MAX7456ADD_DMAH: u8 = 0x05;
const MAX7456ADD_DMAL: u8 = 0x06;
const MAX7456ADD_DMDI: u8 = 0x07;
const MAX7456ADD_CMAH: u8 = 0x09;
const MAX7456ADD_CMAL: u8 = 0x0A;
const MAX7456ADD_CMDI: u8 = 0x0B;
const MAX7456ADD_OSDM: u8 = 0x0C;
const MAX7456ADD_RB0: u8 = 0x10;
const MAX7456ADD_RB15: u8 = 0x1F;
const MAX7456ADD_CMM: u8 = 0x08;
const MAX7456ADD_STAT: u8 = 0xA0;

const NVM_RAM_SIZE: usize = 54;
const WRITE_NVR: u8 = 0xA0;

const CHARS_PER_LINE: u8 = 30;

const VIDEO_LINES_NTSC: u8 = 13;
const VIDEO_LINES_PAL: u8 = 16;
const VIDEO_BUFFER_CHARS_NTSC: u16 = 390;
const VIDEO_BUFFER_CHARS_PAL: u16 = 480;

// Max bytes to update in one call to max7456DrawScreen()
const MAX_BYTES2SEND: i32 = 250;
const MAX_BYTES2SEND_POLLED: i32 = 12;
const MAX_ENCODE_US: i32 = 20;
const MAX_ENCODE_US_POLLED: i32 = 10;

/// previous states initialized outside the valid range to force update on first call
const INVALID_PREVIOUS_REGISTER_STATE: u8 = 255;

/// C-FIX(F-060): Reset und Zeichenspeicher höchstens so lange abwarten.
const WAIT_LIMIT_MS: u32 = 100;

/// C-FIX(F-060): `refresh_all` endet nach höchstens so vielen Durchgängen.
const REFRESH_LIMIT: usize = 1000;

/// Bildnorm, C: `videoSystem_e` (VIDEO_SYSTEM_AUTO, VIDEO_SYSTEM_PAL, VIDEO_SYSTEM_NTSC)
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum VideoSystem {
    Auto,
    Pal,
    Ntsc,
}

/// Hintergrund, C: `displayPortBackground_e`
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Background {
    Transparent,
    Black,
    Gray,
    LightGray,
}

/// C: `max7456Config_t` zusammen mit den Feldern aus `vcdProfile_t`, die der Treiber benutzt.
pub struct Config {
    /// Takt: 0 halb (5 MHz), 1 und andere normal (10 MHz), 2 doppelt (20 MHz)
    pub clock: u8,
    pub video: VideoSystem,
    pub h_offset: i8,
    pub v_offset: i8,
}

/// Der Baustein mit allem Zustand, den C in `static` Variablen hält.
pub struct Max7456 {
    /// Vordergrundebene, mit Leerzeichen (0x20) gefüllt
    buffer: [u8; VIDEO_BUFFER_CHARS_PAL as usize],
    /// Zum Vergleich, welche Zeichen noch gesendet werden müssen
    shadow: [u8; VIDEO_BUFFER_CHARS_PAL as usize],
    /// C: `maxScreenSize`
    max_screen_size: u16,
    /// C: `pos` in max7456DrawScreen
    pos: u16,
    /// C: `videoSignalCfg`
    video_cfg: VideoSystem,
    /// C: `videoSignalReg` (OSD_ENABLE required to trigger first ReInit)
    video_signal_reg: u8,
    /// C: `displayMemoryModeReg`
    dmm_reg: u8,
    /// C: `hosRegValue`, `vosRegValue`
    hos: u8,
    vos: u8,
    /// C: `fontIsLoading`
    font_is_loading: bool,
    /// AT7456E erkannt (CA[8] in CMAL[6] lässt sich schreiben)
    at: bool,
    /// C: `max7456DeviceDetected`
    detected: bool,
    /// C: `deviceBackgroundType`
    background: Background,
    /// C: `previousBlackWhiteRegister`, `previousInvertRegister`
    previous_black_white_register: u8,
    previous_invert_register: u8,
    /// C: `lastSigCheckMs`, `videoDetectTimeMs`, `lastStallCheckMs` in max7456ReInitIfRequired
    last_sig_check_ms: u32,
    video_detect_time_ms: u32,
    last_stall_check_ms: u32,
}

/// C: `spiWriteReg` — eine CS-Phase mit zwei Bytes.
fn write_reg<B: SpiDevice>(bus: &mut B, reg: u8, value: u8) {
    bus.transfer(&[&[reg, value]], &mut []);
}

/// C: `spiWrite` — eine CS-Phase mit einem Byte.
fn write_byte<B: SpiDevice>(bus: &mut B, value: u8) {
    bus.transfer(&[&[value]], &mut []);
}

/// C: `spiReadRegMsk` — sendet `reg | 0x80` und liest ein Byte.
fn read_reg<B: SpiDevice>(bus: &mut B, reg: u8) -> u8 {
    let mut data = [0u8; 1];
    bus.transfer(&[&[reg | MAX7456ADD_READ]], &mut data);
    data[0]
}

/// Schreibt ein Byte-Paar in den Sendepuffer; den Platz hat `draw_screen` vorher geprüft.
fn push_pair(buf: &mut [u8; MAX_BYTES2SEND as usize], index: &mut usize, a: u8, b: u8) {
    if let Some(pair) = buf.get_mut(*index..*index + 2) {
        pair.copy_from_slice(&[a, b]);
        *index += 2;
    }
}

/// C: `VIN_IS_PAL`
fn vin_is_pal(val: u8) -> bool {
    val & STAT_LOS == 0 && val & STAT_PAL != 0
}

/// C: `VIN_IS_NTSC`
fn vin_is_ntsc(val: u8) -> bool {
    val & STAT_LOS == 0 && val & STAT_NTSC != 0
}

/// C: `VIN_IS_NTSC_alt` (Kluege: !LOS && !PAL gilt als NTSC)
fn vin_is_ntsc_alt(val: u8) -> bool {
    val & STAT_LOS == 0 && val & STAT_PAL == 0
}

/// C: `VIDEO_MODE_IS_PAL`
fn video_mode_is_pal(val: u8) -> bool {
    val & VIDEO_MODE_MASK == VIDEO_MODE_PAL
}

/// C: `VIDEO_MODE_IS_NTSC`
fn video_mode_is_ntsc(val: u8) -> bool {
    val & VIDEO_MODE_MASK == VIDEO_MODE_NTSC
}

impl Max7456 {
    /// Richtet den Baustein ein und erkennt ihn und seinen Typ.
    ///
    /// `None`: MAX7456_INIT_NOT_FOUND (OSDM Register ungleich 0x1B oder Reset läuft nicht an).
    ///
    /// C: src/main/drivers/max7456.c:345 (max7456Init), src/main/drivers/max7456.c:786 (max7456HardwareReset)
    pub fn init<B: SpiDevice>(bus: &mut B, cfg: &Config) -> Option<Self> {
        // C initialisiert hier alle Ebenen mit Leerzeichen; es gibt nur die Vordergrundebene.
        // max7456HardwareReset ohne Pin: 50 ms auf das Einschalten warten.
        bus.delay_ms(50);

        // Detect MAX7456 existence and device type. Do this at half the speed for safety.
        bus.set_max_clock(MAX7456_INIT_MAX_SPI_CLK_HZ);

        // Write 0xff to conclude any current SPI transaction the MAX7456 is expecting
        write_byte(bus, END_STRING);

        // This register is not modified in this driver, therefore ensured to remain at its default value (0x1B).
        if read_reg(bus, MAX7456ADD_OSDM) != 0x1B {
            return None;
        }

        // Detect device type by writing and reading CA[8] bit at CMAL[6].
        // This is a bit for accessing second half of character glyph storage, supported only by AT variant.
        write_reg(bus, MAX7456ADD_CMAL, 1 << 6);
        let at = read_reg(bus, MAX7456ADD_CMAL) & (1 << 6) != 0;

        // Determine SPI clock divisor based on config and the device type (USE_OVERCLOCK).
        let clock_hz = match cfg.clock {
            0 => MAX7456_MAX_SPI_CLK_HZ / 2,
            2 => MAX7456_MAX_SPI_CLK_HZ * 2,
            _ => MAX7456_MAX_SPI_CLK_HZ,
        };
        bus.set_max_clock(clock_hz);

        // force soft reset on Max7456
        write_reg(bus, MAX7456ADD_VM0, MAX7456_RESET);

        // Wait for 200us before polling for completion of reset
        bus.delay_us(200);

        // Wait for reset to complete; C-FIX(F-060): höchstens 100 ms, dann gilt der Baustein als nicht gefunden.
        let start = bus.now_ms();
        loop {
            if read_reg(bus, MAX7456ADD_VM0) & MAX7456_RESET == 0 {
                break;
            }
            if bus.now_ms().wrapping_sub(start) >= WAIT_LIMIT_MS {
                return None;
            }
        }

        // Setup values to write to registers
        Some(Self {
            buffer: [0x20; VIDEO_BUFFER_CHARS_PAL as usize],
            shadow: [0; VIDEO_BUFFER_CHARS_PAL as usize],
            max_screen_size: VIDEO_BUFFER_CHARS_PAL,
            pos: 0,
            video_cfg: cfg.video,
            video_signal_reg: OSD_ENABLE,
            dmm_reg: 0,
            hos: (32 - i32::from(cfg.h_offset)) as u8,
            vos: (16 - i32::from(cfg.v_offset)) as u8,
            font_is_loading: false,
            at,
            detected: true,
            background: Background::Transparent,
            previous_black_white_register: INVALID_PREVIOUS_REGISTER_STATE,
            previous_invert_register: INVALID_PREVIOUS_REGISTER_STATE,
            last_sig_check_ms: 0,
            video_detect_time_ms: 0,
            // offset so that it doesn't coincide with the signal check
            last_stall_check_ms: MAX7456_STALL_CHECK_INTERVAL_MS / 2,
        })
    }

    /// AT7456E erkannt.
    ///
    /// C: src/main/drivers/max7456.c:396 (max7456DeviceType)
    pub fn is_at(&self) -> bool {
        self.at
    }

    /// Zahl der Zeilen der aktuellen Bildnorm.
    ///
    /// C: src/main/drivers/max7456.c:270 (max7456GetRowsCount)
    pub fn rows(&self) -> u8 {
        if self.video_signal_reg & VIDEO_MODE_PAL != 0 {
            VIDEO_LINES_PAL
        } else {
            VIDEO_LINES_NTSC
        }
    }

    /// C: src/main/drivers/max7456.c:247 (max7456SetRegisterVM1)
    fn set_register_vm1<B: SpiDevice>(&self, bus: &mut B) {
        let mut background_gray = BACKGROUND_BRIGHTNESS_28; // this is the device default background gray level
        let mut vm1_register = BLINK_TIME_1 | BLINK_DUTY_CYCLE_75_25; // device defaults
        if self.background != Background::Transparent {
            vm1_register |= BACKGROUND_MODE_GRAY;
            background_gray = match self.background {
                Background::Black => BACKGROUND_BRIGHTNESS_0,
                Background::LightGray => BACKGROUND_BRIGHTNESS_49,
                _ => BACKGROUND_BRIGHTNESS_28,
            };
        }
        vm1_register |= background_gray << 4;
        write_reg(bus, MAX7456ADD_VM1, vm1_register);
    }

    /// Setzt die Hintergrund Helligkeit und schreibt VM1.
    ///
    /// C: src/main/drivers/max7456.c:811 (max7456SetBackgroundType)
    pub fn set_background<B: SpiDevice>(&mut self, bus: &mut B, kind: Background) {
        self.background = kind;
        self.set_register_vm1(bus);
    }

    /// Setzt inversion of black and white pixels.
    ///
    /// C: src/main/drivers/max7456.c:454 (max7456Invert)
    pub fn invert<B: SpiDevice>(&mut self, bus: &mut B, invert: bool) {
        if invert {
            self.dmm_reg |= INVERT_PIXEL_COLOR;
        } else {
            self.dmm_reg &= !INVERT_PIXEL_COLOR;
        }

        if self.dmm_reg != self.previous_invert_register {
            // clear the shadow buffer so all characters will be redrawn with the proper invert state
            self.clear_shadow_buffer();
            self.previous_invert_register = self.dmm_reg;
            write_reg(bus, MAX7456ADD_DMM, self.dmm_reg);
        }
    }

    /// Sets the brightness of black and white pixels.
    ///
    /// C: src/main/drivers/max7456.c:477 (max7456Brightness)
    pub fn brightness<B: SpiDevice>(&mut self, bus: &mut B, black: u8, white: u8) {
        let reg = black.wrapping_shl(2) | 3u8.wrapping_sub(white);

        if reg != self.previous_black_white_register {
            self.previous_black_white_register = reg;
            // Set all rows to same charactor black/white level
            let mut buf = [0u8; 32];
            let mut j = 0;
            for i in MAX7456ADD_RB0..=MAX7456ADD_RB15 {
                buf[j] = i;
                buf[j + 1] = reg;
                j += 2;
            }
            bus.transfer(&[&buf], &mut []);
        }
    }

    /// Füllt die Vordergrundebene mit dem Leerzeichen (0x20).
    ///
    /// C: src/main/drivers/max7456.c:492 (max7456ClearScreen), src/main/drivers/max7456.c:283 (max7456ClearLayer)
    pub fn clear(&mut self) {
        self.buffer.fill(0x20);
    }

    /// C: src/main/drivers/max7456.c:497 (max7456WriteChar)
    pub fn write_char(&mut self, x: u8, y: u8, c: u8) {
        if x < CHARS_PER_LINE && y < VIDEO_LINES_PAL {
            let i = usize::from(y) * usize::from(CHARS_PER_LINE) + usize::from(x);
            if let Some(b) = self.buffer.get_mut(i) {
                *b = c;
            }
        }
    }

    /// Schreibt Text ab (x, y); endet bei einem Byte 0 oder am Zeilenende.
    ///
    /// C: src/main/drivers/max7456.c:505 (max7456Write)
    pub fn write(&mut self, x: u8, y: u8, text: &[u8]) {
        if y < VIDEO_LINES_PAL {
            let buffer_y_offset = usize::from(y) * usize::from(CHARS_PER_LINE);
            let width = usize::from(CHARS_PER_LINE).saturating_sub(usize::from(x));
            for (i, &c) in text.iter().enumerate() {
                if c == 0 || i >= width {
                    break;
                }
                if let Some(b) = self.buffer.get_mut(buffer_y_offset + usize::from(x) + i) {
                    *b = c;
                }
            }
        }
    }

    /// When clearing the shadow buffer we fill with 0 so that the characters will
    /// be flagged as changed when compared to the 0x20 used in the layer buffers.
    ///
    /// C: src/main/drivers/max7456.c:277 (max7456ClearShadowBuffer)
    fn clear_shadow_buffer(&mut self) {
        let n = usize::from(self.max_screen_size);
        self.shadow[..n].fill(0);
    }

    /// C: src/main/drivers/max7456.c:550 (max7456BuffersSynced)
    pub fn buffers_synced(&self) -> bool {
        let n = usize::from(self.max_screen_size);
        self.buffer[..n] == self.shadow[..n]
    }

    /// C: src/main/drivers/max7456.c:288 (max7456ReInit)
    fn reinit<B: SpiDevice>(&mut self, bus: &mut B) {
        match self.video_cfg {
            VideoSystem::Pal => {
                self.video_signal_reg = VIDEO_MODE_PAL | OSD_ENABLE;
            }
            VideoSystem::Ntsc => {
                self.video_signal_reg = VIDEO_MODE_NTSC | OSD_ENABLE;
            }
            VideoSystem::Auto => {
                let srdata = read_reg(bus, MAX7456ADD_STAT);
                if vin_is_ntsc(srdata) {
                    self.video_signal_reg = VIDEO_MODE_NTSC | OSD_ENABLE;
                } else {
                    // VIN_IS_PAL oder kein gueltiges Signal: fallback to default (PAL)
                    self.video_signal_reg = VIDEO_MODE_PAL | OSD_ENABLE;
                }
            }
        }

        if self.video_signal_reg & VIDEO_MODE_PAL != 0 {
            // PAL
            self.max_screen_size = VIDEO_BUFFER_CHARS_PAL;
        } else {
            // NTSC
            self.max_screen_size = VIDEO_BUFFER_CHARS_NTSC;
        }

        // Set all rows to same charactor black/white level
        self.previous_black_white_register = INVALID_PREVIOUS_REGISTER_STATE;
        self.brightness(bus, 0, 2);
        // Re-enable MAX7456 (last function call disables it)

        // Make sure the Max7456 is enabled
        write_reg(bus, MAX7456ADD_VM0, self.video_signal_reg);
        write_reg(bus, MAX7456ADD_HOS, self.hos);
        write_reg(bus, MAX7456ADD_VOS, self.vos);

        self.set_register_vm1(bus);

        // Clear shadow to force redraw all screen
        self.clear_shadow_buffer();
    }

    /// Prüft Signal und Baustein und richtet bei Bedarf neu ein. Rückgabe: neu eingerichtet.
    ///
    /// C: src/main/drivers/max7456.c:560 (max7456ReInitIfRequired)
    pub fn reinit_if_required<B: SpiDevice>(&mut self, bus: &mut B, force: bool) -> bool {
        let now_ms = bus.now_ms();

        let mut stalled = false;
        if force
            || self
                .last_stall_check_ms
                .wrapping_add(MAX7456_STALL_CHECK_INTERVAL_MS)
                < now_ms
        {
            self.last_stall_check_ms = now_ms;

            // Write 0xff to conclude any current SPI transaction the MAX7456 is expecting
            write_byte(bus, END_STRING);

            stalled = read_reg(bus, MAX7456ADD_VM0) != self.video_signal_reg;
        }

        if stalled {
            self.reinit(bus);
        } else if self.video_cfg == VideoSystem::Auto
            && now_ms.wrapping_sub(self.last_sig_check_ms) > MAX7456_SIGNAL_CHECK_INTERVAL_MS
        {
            // Write 0xff to conclude any current SPI transaction the MAX7456 is expecting
            write_byte(bus, END_STRING);

            // Adjust output format based on the current input format.
            let video_sense = read_reg(bus, MAX7456ADD_STAT);

            if video_sense & STAT_LOS != 0 {
                self.video_detect_time_ms = 0;
            } else if (vin_is_pal(video_sense) && video_mode_is_ntsc(self.video_signal_reg))
                || (vin_is_ntsc_alt(video_sense) && video_mode_is_pal(self.video_signal_reg))
            {
                if self.video_detect_time_ms != 0 {
                    if bus.now_ms().wrapping_sub(self.video_detect_time_ms)
                        > VIDEO_SIGNAL_DEBOUNCE_MS
                    {
                        self.reinit(bus);
                    }
                } else {
                    // Wait for signal to stabilize
                    self.video_detect_time_ms = bus.now_ms();
                }
            }

            self.last_sig_check_ms = now_ms;
        }

        stalled
    }

    /// Sendet geänderte Zeichen zum Baustein. Rückgabe `true`: Bild noch nicht fertig.
    ///
    /// C: src/main/drivers/max7456.c:629 (max7456DrawScreen)
    pub fn draw_screen<B: SpiDevice>(&mut self, bus: &mut B) -> bool {
        if !self.font_is_loading {
            let use_dma = bus.has_dma();
            let mut max_spi_buf_start_index = if use_dma {
                MAX_BYTES2SEND
            } else {
                MAX_BYTES2SEND_POLLED
            };
            let max_encode_time = if use_dma {
                MAX_ENCODE_US
            } else {
                MAX_ENCODE_US_POLLED
            };

            // Abort for now if the bus is still busy
            if bus.busy() {
                // Not finished yet
                return true;
            }

            let start_time = bus.now_us();

            // Allow for an ESCAPE, a reset of DMM and a two byte MAX7456ADD_DMM command at end of buffer
            max_spi_buf_start_index -= 4;

            let pos_limit = i32::from(self.pos) + i32::from(self.max_screen_size) / 2;

            // Initialise the transfer buffer
            let mut spi_buf = [0u8; MAX_BYTES2SEND as usize];
            let mut index = 0usize;
            let mut set_address = true;
            let mut auto_inc = false;
            while (index as i32) < max_spi_buf_start_index
                && i32::from(self.pos) < pos_limit
                && (bus.now_us().wrapping_sub(start_time) as i32) < max_encode_time
            {
                let p = usize::from(self.pos);
                if self.buffer[p] != self.shadow[p] {
                    if self.buffer[p] == END_STRING {
                        self.buffer[p] = b' ';
                    }

                    let new_address = set_address || !auto_inc;
                    if new_address {
                        // C-FIX(F-060): Hinter dem letzten Zeichen (479) gibt es keine Änderung
                        // mehr; C liest dort hinter das Ende der Puffer.
                        let next_differs =
                            p + 1 < self.buffer.len() && self.buffer[p + 1] != self.shadow[p + 1];
                        // C-FIX(F-073): Passen das Zeichen und der Abschluss des Autoinkrements
                        // nicht mehr hinein, folgt es im nächsten Durchgang.
                        let needed = if next_differs { 8 + 4 } else { 8 };
                        if index + needed > spi_buf.len() {
                            break;
                        }
                        // It's worth auto incrementing
                        auto_inc = next_differs;
                        let dmm = if next_differs {
                            self.dmm_reg | DMM_AUTO_INC
                        } else {
                            self.dmm_reg
                        };
                        let [high, low] = self.pos.to_be_bytes();
                        push_pair(&mut spi_buf, &mut index, MAX7456ADD_DMM, dmm);
                        push_pair(&mut spi_buf, &mut index, MAX7456ADD_DMAH, high);
                        push_pair(&mut spi_buf, &mut index, MAX7456ADD_DMAL, low);
                        set_address = false;
                    }

                    let c = self.buffer[p];
                    push_pair(&mut spi_buf, &mut index, MAX7456ADD_DMDI, c);
                    self.shadow[p] = c;
                } else if !set_address {
                    set_address = true;
                    if auto_inc {
                        push_pair(&mut spi_buf, &mut index, MAX7456ADD_DMDI, END_STRING);
                    }
                }

                self.pos += 1;
                if self.pos >= self.max_screen_size {
                    self.pos = 0;
                    break;
                }
            }

            if auto_inc {
                if !set_address {
                    push_pair(&mut spi_buf, &mut index, MAX7456ADD_DMDI, END_STRING);
                }
                push_pair(&mut spi_buf, &mut index, MAX7456ADD_DMM, self.dmm_reg);
            }

            if index > 0 {
                bus.start_write(&[&spi_buf[..index]]);
                // Non-blocking, so transfer still in progress if using DMA
            }
        }

        self.pos != 0
    }

    /// Richtet bei Bedarf neu ein und zeichnet das ganze Bild.
    ///
    /// C: src/main/drivers/max7456.c:740 (max7456RefreshAll)
    pub fn refresh_all<B: SpiDevice>(&mut self, bus: &mut B) {
        self.reinit_if_required(bus, true);
        // C-FIX(F-060): höchstens 1000 Durchgänge, damit das Warten ein Ende hat
        for _ in 0..REFRESH_LIMIT {
            if !self.draw_screen(bus) {
                break;
            }
        }
    }

    /// Schreibt ein Zeichen in den Zeichenspeicher (NVM). Rückgabe `false`: nicht erkannt
    /// oder Frist abgelaufen.
    ///
    /// C: src/main/drivers/max7456.c:746 (max7456WriteNvm)
    pub fn write_nvm<B: SpiDevice>(
        &mut self,
        bus: &mut B,
        c: u8,
        data: &[u8; NVM_RAM_SIZE],
    ) -> bool {
        if !self.detected {
            return false;
        }

        // Block pending completion of any prior SPI access
        bus.wait();

        // disable display
        self.font_is_loading = true;
        write_reg(bus, MAX7456ADD_VM0, 0);

        write_reg(bus, MAX7456ADD_CMAH, c); // set start address high

        for (x, &b) in data.iter().enumerate() {
            write_reg(bus, MAX7456ADD_CMAL, x as u8); // set start address low
            write_reg(bus, MAX7456ADD_CMDI, b);
        }

        // Transfer 54 bytes from shadow ram to NVM
        write_reg(bus, MAX7456ADD_CMM, WRITE_NVR);

        // Wait until bit 5 in the status register returns to 0 (12ms);
        // C-FIX(F-060): höchstens 100 ms, dann meldet der Aufruf einen Fehler.
        let start = bus.now_ms();
        loop {
            if read_reg(bus, MAX7456ADD_STAT) & STAT_NVR_BUSY == 0 {
                return true;
            }
            if bus.now_ms().wrapping_sub(start) >= WAIT_LIMIT_MS {
                return false;
            }
        }
    }
}
