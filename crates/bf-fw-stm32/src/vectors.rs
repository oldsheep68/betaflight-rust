// SPDX-License-Identifier: GPL-3.0-or-later

//! Interrupt-Funktionen aller STM32F4, an einer Stelle: Fehlt eine, stürzt die Firmware beim ersten Interrupt ab.
//! Die Firmware ruft `bf_fw_stm32::stm32f4_interrupts!();` auf, mit `f405` zusätzlich für dessen Schnittstellen.

/// Braucht `use stm32_metapac::interrupt;` im Modul der Firmware.
#[macro_export]
macro_rules! stm32f4_interrupts {
    () => {
        #[interrupt]
        fn OTG_FS() {
            bf_hal_stm32::usb::on_irq()
        }

        // EXTI-Interrupt-Handler: Maske je Kanal (EXTI0..EXTI15_10).
        // C: `EXTI_IRQHandler` in `src/platform/STM32/exti.c`.
        #[interrupt]
        fn EXTI0() {
            $crate::gyro_hw::on_exti_irq(0x0001)
        }

        #[interrupt]
        fn EXTI1() {
            $crate::gyro_hw::on_exti_irq(0x0002)
        }

        #[interrupt]
        fn EXTI2() {
            $crate::gyro_hw::on_exti_irq(0x0004)
        }

        #[interrupt]
        fn EXTI3() {
            $crate::gyro_hw::on_exti_irq(0x0008)
        }

        #[interrupt]
        fn EXTI4() {
            $crate::gyro_hw::on_exti_irq(0x0010)
        }

        #[interrupt]
        fn EXTI9_5() {
            $crate::gyro_hw::on_exti_irq(0x03E0)
        }

        #[interrupt]
        fn EXTI15_10() {
            $crate::gyro_hw::on_exti_irq(0xFC00)
        }

        // DMA2_STREAM2: Empfangs-Interrupt fuer den Gyro-DMA.
        // C: `SPI_DMA_IRQHandler` in `src/platform/STM32/bus_spi_stdperiph.c`.
        #[interrupt]
        fn DMA2_STREAM2() {
            $crate::gyro_hw::on_dma_irq()
        }

        // DMA-Ströme der Motorausgabe: alle Ströme aus `TIMER_DMA` und den
        // Überlaufströmen der Timer, die `motor_setup` vergeben kann, ausser
        // DMA2_STREAM2 — der gehört dem Gyro und ist für Motoren belegt
        // (`motor_busy` in `run.rs`), deshalb bleibt sein Handler oben unangetastet.
        // Der Kanal ergänzt `motor_hw::on_dma` aus der eingerichteten Aufteilung.
        // C: `motor_DMA_IRQHandler` (`src/platform/STM32/pwm_output_dshot.c`) und
        // `bbDMAIrqHandler` (`src/platform/STM32/dshot_bitbang.c`).
        fn motor_dma(controller: u8, stream: u8) {
            $crate::motor_hw::on_dma(bf_hal_stm32::motor::Stream {
                controller,
                stream,
                channel: 0,
            });
        }

        #[interrupt]
        fn DMA1_STREAM0() {
            motor_dma(1, 0);
        }

        #[interrupt]
        fn DMA1_STREAM1() {
            motor_dma(1, 1);
        }

        #[interrupt]
        fn DMA1_STREAM2() {
            motor_dma(1, 2);
        }

        #[interrupt]
        fn DMA1_STREAM3() {
            motor_dma(1, 3);
        }

        #[interrupt]
        fn DMA1_STREAM4() {
            motor_dma(1, 4);
        }

        #[interrupt]
        fn DMA1_STREAM5() {
            motor_dma(1, 5);
        }

        #[interrupt]
        fn DMA1_STREAM6() {
            motor_dma(1, 6);
        }

        #[interrupt]
        fn DMA1_STREAM7() {
            motor_dma(1, 7);
        }

        #[interrupt]
        fn DMA2_STREAM1() {
            motor_dma(2, 1);
        }

        #[interrupt]
        fn DMA2_STREAM3() {
            motor_dma(2, 3);
        }

        #[interrupt]
        fn DMA2_STREAM4() {
            motor_dma(2, 4);
        }

        #[interrupt]
        fn DMA2_STREAM5() {
            motor_dma(2, 5);
        }

        #[interrupt]
        fn DMA2_STREAM6() {
            motor_dma(2, 6);
        }

        #[interrupt]
        fn DMA2_STREAM7() {
            motor_dma(2, 7);
        }

        #[interrupt]
        fn I2C1_EV() {
            $crate::i2c_hw::on_event_irq()
        }

        #[interrupt]
        fn I2C1_ER() {
            $crate::i2c_hw::on_error_irq()
        }

        #[interrupt]
        fn USART1() {
            $crate::uart_hw::on_irq(1)
        }

        #[interrupt]
        fn USART2() {
            $crate::uart_hw::on_irq(2)
        }

        #[interrupt]
        fn USART6() {
            $crate::uart_hw::on_irq(6)
        }
    };
    (f405) => {
        $crate::stm32f4_interrupts!();

        #[interrupt]
        fn UART4() {
            $crate::uart_hw::on_irq(4)
        }

        #[interrupt]
        fn UART5() {
            $crate::uart_hw::on_irq(5)
        }

        #[interrupt]
        fn USART3() {
            $crate::uart_hw::on_irq(3)
        }
    };
}

/// Interrupt-Funktionen des STM32G473/G474. Braucht `use stm32_metapac::interrupt;` im Modul der Firmware.
#[macro_export]
macro_rules! stm32g4_interrupts {
    // Muss zuerst stehen: Die leere Liste passte sonst auf die Regel darunter.
    () => {
        $crate::stm32g4_interrupts! {
            USB_LP => bf_hal_g4::usb::on_irq();
            // Gyro
            EXTI0 => $crate::gyro_hw::on_exti_irq(0x0001);
            EXTI1 => $crate::gyro_hw::on_exti_irq(0x0002);
            EXTI2 => $crate::gyro_hw::on_exti_irq(0x0004);
            EXTI3 => $crate::gyro_hw::on_exti_irq(0x0008);
            EXTI4 => $crate::gyro_hw::on_exti_irq(0x0010);
            EXTI9_5 => $crate::gyro_hw::on_exti_irq(0x03E0);
            EXTI15_10 => $crate::gyro_hw::on_exti_irq(0xFC00);
            DMA2_CHANNEL6 => $crate::gyro_hw::on_dma_irq();
            // Motoren
            DMA1_CHANNEL1 => $crate::motor_hw::on_dma(1);
            DMA1_CHANNEL2 => $crate::motor_hw::on_dma(2);
            DMA1_CHANNEL3 => $crate::motor_hw::on_dma(3);
            DMA1_CHANNEL4 => $crate::motor_hw::on_dma(4);
            USART1 => $crate::uart_hw::on_irq(1);
            USART2 => $crate::uart_hw::on_irq(2);
            USART3 => $crate::uart_hw::on_irq(3);
            UART4 => $crate::uart_hw::on_irq(4);
            UART5 => $crate::uart_hw::on_irq(5);
        }
    };
    ($($name:ident => $call:expr;)+) => {
        $(#[interrupt]
        fn $name() {
            $call
        })+
    };
}
