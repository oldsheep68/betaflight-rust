# Air75: erster Flug mit OSD und CRSF-Telemetrie (1.1.2027)

Firmware `STM32G474-osd.hex` (sha256 beginnt mit d31961ee5577, Code-Stand 3973c33), Einstellungen wie beim Flug davor.

Am Board gemessen (USB, ohne Akku): OSD-Chip MAX7456 mit 30 x 13 Zeichen erkannt, Rechenlast 60 %, OSD-Aufgabe 1,5 %.

Vom Piloten berichtet, nicht mit Messgerät geprüft:
- fliegt gut, OSD ist sichtbar
- Akku und Stromverbrauch erscheinen am ELRS-Sender
- verbrauchte mAh sind vom Wert her vernünftig

Offen (Stand des ersten Flugs): Spannung nicht mit Messgerät verglichen; VTX-Kanal zeigt `?` (später behoben, siehe unten).

## Aufgaben

```
Task list             rate/hz  max/us  avg/us maxload avgload  total/ms   late    run reqd/us
00 - (         SYSTEM)     10       2       1    0.0%    0.0%         0      2     95       1
02 - (           GYRO)   7874      63       9   49.6%    7.6%       731      0  74688       0
03 - (         FILTER)   3942      76      37   29.9%   14.5%      1415      0  37344       0
04 - (            PID)   3943     145      85   57.1%   33.5%      3185      0  37344       0
05 - (            ACC)    925      15       5    1.3%    0.5%        48     25   8908      11
06 - (       ATTITUDE)     98      22      14    0.2%    0.1%        12      2    931      20
07 - (             RX)     96      40      26    0.9%    0.7%        82      7   2790      25
08 - (         SERIAL)     97   13385      40  129.9%    0.3%        44      0    924      43
10 - (BATTERY_VOLTAGE)     50       7       2    0.0%    0.0%         1      1    471       5
11 - (BATTERY_CURRENT)     50       7       1    0.0%    0.0%         0      4    471       4
12 - ( BATTERY_ALERTS)      5       8       2    0.0%    0.0%         0      1     48       7
13 - (         BEEPER)     97      22      14    0.2%    0.1%        13      2    924      21
24 - (      TELEMETRY)    489      30       1    1.4%    0.0%        34      3   4418      16
27 - (            OSD)     12      48      23    9.5%    1.5%       137     72   7600      43
Check Functions (RX, ...)          82       7            0.6%        69
Total                                                   58.8%
```

## VTX-Steuerung (1.1.2027, am Tisch, USB, ohne Akku und Props)

Code-Stand 7778cc0, `STM32G474-vtx2.hex` (sha256 beginnt mit e2a0ad6a2852), SmartAudio an UART2, Eindraht, 4800 Baud.

- Erste Fassung (e6cc395): keine Antwort des Videosenders. Es fehlte das Null-Byte vor jedem Rahmen (`UART_TRAIT_BIDIR_PP_PREPEND`, in C auf jedem STM32 aktiv). Der Vergleich am PC konnte das nicht zeigen, weil das C-Orakel ohne diese Chip-Eigenschaft gebaut ist.
- Danach gemeldet vom Videosender selbst: 5769 MHz, nach dem Umstellen 5806 MHz, danach wieder 5769 MHz. Leistung blieb auf Stufe 1. Nichts gespeichert.
- Vom Nutzer in der Brille bestätigt: Umschalten sichtbar, `R:4:25` im OSD, Schriftgrösse normal.

Rechenlast 62 bis 63 %. Nicht geprüft: Leistung umstellen, Pit-Modus, Schalter und Knüppel, Tramp, im Flug.
