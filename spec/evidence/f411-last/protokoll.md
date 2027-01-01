# F411: Rechenlast von C und Rust auf dem CRAZYBEEF4DX (1.1.2027)

Gleiche Werte auf allen Ständen: BMI270 mit 3,2 kHz, `pid_process_denom = 1`, `dshot_bidir = ON`, DSHOT300, Drehzahlfilter mit 3 Oberwellen, 1 dynamischer Notch. USB-Strom, ohne Akku, ohne Empfänger, Motoren aus.

| Stand | Takt | Last | ATTITUDE (soll 99 Hz) |
|---|---|---|---|
| C-Original 2026.12.2 | 108 MHz | 42,3 % | 99 |
| Rust vorher, alles auf Grösse | 96 MHz | 82,0 % | 12 |
| Regler, Sensoren, Mathematik auf Tempo | 96 MHz | 77,1 % | 82 |
| dazu Chiptreiber | 96 MHz | 69,4 % | 90 |
| dazu `bf-core` | 96 MHz | 62,5 % | 97 |
| dazu Takt wie in C | 108 MHz | 55,9 % | 98 |

Nicht gemessen: OSD (das Board hat keinen MAX7456), laufende Motoren, Empfänger. Das C-Original hatte zusätzlich OSD über MSP, CMS und VTX-Steuerung aktiv.
Danach Original zurückgespielt: Flash bitgenau, Einstellungen gleich.

## c
```
00 - (         SYSTEM)     10       6       0    0.0%    0.0%         0      1    144       5
01 - (         SYSTEM)    919       7       1    0.6%    0.1%        15     25  13315       4
02 - (           GYRO)   3231       9       3    2.9%    1.2%       260      0  46338       0
03 - (         FILTER)   3231      56      43   18.0%   14.0%      3038      0  46338       0
04 - (            PID)   3231     100      82   32.3%   26.6%      5785      0  46338       0
05 - (            ACC)    782      22       4    1.7%    0.3%        82      3  11240      14
06 - (       ATTITUDE)     99      26       9    0.2%    0.0%        21      0   1426      17
07 - (             RX)     20      31      21    0.1%    0.1%        29      1    864      20
08 - (         SERIAL)     98     251       3    2.4%    0.0%        19      0   1419      56
09 - (       DISPATCH)    931       8       0    0.7%    0.0%        16     12  13332       5
10 - (BATTERY_VOLTAGE)    198       8       2    0.1%    0.0%         9      3   2838       2
11 - (BATTERY_CURRENT)     50       2       0    0.0%    0.0%         1      0    714       5
12 - ( BATTERY_ALERTS)      5       7       1    0.0%    0.0%         0      1     72       6
13 - (         BEEPER)     98      14       4    0.1%    0.0%         8      0   1419      13
14 - (      TELEMETRY)    463       6       0    0.2%    0.0%        18     25   6714       5
15 - (            OSD)     12      22       4    0.0%    0.0%        11     22   1892       7
17 - (            CMS)     20       4       1    0.0%    0.0%         0      2    286       3
18 - (        VTXCTRL)      5       1       0    0.0%    0.0%         0      0     72       1
20 - (    ADCINTERNAL)      1       4       2    0.0%    0.0%         0      0     14       3
22 - (  SPEED_NEGOT'N)     98       6       1    0.0%    0.0%         2      4   1419       2
23 - (      OSD_CTEXT)     98      11       0    0.1%    0.0%         1      3   1419       4
Total                                                   42.3%
MCU: STM32F411xE CLK=108MHz (PLLP-HSE), Vref=3.31V, Core temp=55degC
CPU:42%, cycle time: 310, GYRO rate: 3231, RX rate: 0, System rate: 10
```

## rust
```
00 - (         SYSTEM)     10       2       1    0.0%    0.0%         0      0    140       4
02 - (           GYRO)   3203      65      25   20.8%    8.3%      1828      0  46195       0
03 - (         FILTER)   3203     120      81   38.4%   25.9%      5874      0  46195       0
04 - (            PID)   3203     173     147   55.4%   47.1%     10224      0  46195       0
05 - (            ACC)    433      36       7    1.5%    0.3%        71      5   5680       7
06 - (       ATTITUDE)     12      47      29    0.0%    0.0%        10    142    219      12
07 - (             RX)      3     158     109    0.1%    0.1%        38    121    124      21
08 - (         SERIAL)     32    3201      99   10.2%    0.3%       109      0    444      19
10 - (BATTERY_VOLTAGE)     24      44      15    0.1%    0.0%        16    205    427      13
11 - (BATTERY_CURRENT)     20      41      12    0.0%    0.0%         6     14    287       9
12 - ( BATTERY_ALERTS)      4       5       4    0.0%    0.0%         0      0     55       9
13 - (         BEEPER)      8      70      55    0.0%    0.0%        11    116    135      11
24 - (      TELEMETRY)    200       3       1    0.0%    0.0%        27      1   2794       1
Total                                                   82.0%
MCU: STM32F411xE CLK=96MHz (PLLP-HSE), Vref=3.31V, Core temp=55degC
CPU:84%, cycle time: 309, GYRO rate: 3236, RX rate: 0, System rate: 10
```

## r108
```
00 - (         SYSTEM)     10      25       1    0.0%    0.0%         0      3    103      24
02 - (           GYRO)   3231      35      10   11.3%    3.3%       602      0  33330       0
03 - (         FILTER)   3231      81      50   26.1%   16.2%      2968      0  33330       0
04 - (            PID)   3231     132     107   42.6%   34.8%      6215      0  33330       0
05 - (            ACC)    875      32       4    2.7%    0.4%        80     16   8700      23
06 - (       ATTITUDE)     98      45      17    0.4%    0.1%        34      2   1010      44
07 - (             RX)     20      84      37    0.3%    0.2%        45     36    621      27
08 - (         SERIAL)     97    2650      78   25.7%    0.7%       151      0    996      82
10 - (BATTERY_VOLTAGE)    189      31       3    0.5%    0.0%        13      7   1988      29
11 - (BATTERY_CURRENT)     50      29       1    0.1%    0.0%         2      2    513      28
12 - ( BATTERY_ALERTS)      5      27       3    0.0%    0.0%         0      3     51      26
13 - (         BEEPER)     97      60      27    0.5%    0.2%        40      3    997      59
24 - (      TELEMETRY)    459      29       1    1.3%    0.0%        48     22   4672      27
Total                                                   55.9%
MCU: STM32F411xE CLK=108MHz (PLLP-HSE), Vref=3.31V, Core temp=55degC
CPU:56%, cycle time: 309, GYRO rate: 3232, RX rate: 0, System rate: 10
```
