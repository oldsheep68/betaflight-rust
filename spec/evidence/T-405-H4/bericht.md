# Rust auf dem CRAZYBEEF4DX (STM32F411), 1.1.2027

Ohne Akku, Motoren nicht angesteuert, Speicherchip (W25Q128) nicht beschrieben. Original 4.5.2 vorher zweimal gleich gelesen.
Erstes Board mit BMI270 und erstes mit angeschlossener Akkuüberwachung.

- BMI270: 3250 Messungen/s, alle Signale bedient, keine Abbrüche, Abstand 297 bis 322 µs, DMA 38 µs. Die Temperatur wird nicht gelesen.
- Läufe je Sekunde: GYRO, FILTER, PID 3232; ACC 944; ATTITUDE 99; RX 60; SERIAL 98; BATTERY_VOLTAGE und _CURRENT 50; _ALERTS 5.
  Last 30 %, Stapel 23924 Bytes nie benutzt.
- Akku: 0 Zellen, 0,01 V, Zustand `NOT_PRESENT` wie im Original. Mit Akku noch nicht geprüft.
- Summer PC15: 24 Wechsel, 0 Pegelfehler.
- SERIAL braucht im längsten Fall 12,9 ms (Ausgabe der Befehlszeile).
