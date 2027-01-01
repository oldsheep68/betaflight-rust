# Uhr des C-Originals 2026.12.2 auf demselben JHEF405PRO, 2026-12-29
Gemessen über MSP_SET_RTC/MSP_RTC (beruht auf `millis()`) gegen die monotone Uhr des PCs, bestes von 20 Paaren je Messpunkt, Latenz unter 3 ms.

| nach | Abweichung |
|---|---|
| 25,5 s | -0,0698 % |
| 50,9 s | -0,0759 % |
| 76,6 s | -0,0740 % |

Rust (H3, 5 × 60 s): Mittel -0,0766 %. Die Abweichung kommt also vom Taktgeber des Boards.
