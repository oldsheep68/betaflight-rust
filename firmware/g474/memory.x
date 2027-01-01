/* Speicherlayout STM32G474 (geprüfte Grundlage, T-694).
   Der Konfigurationsbereich 0x08004000-0x08005FFF (FLASH_CONFIG im
   Original-Linkerskript stm32_flash_g474.ld) bleibt leer: Vektortabelle
   in 0x08000000, Firmware ab _stext = 0x08006000. FLASH1 im
   C-Linkerskript ist 496K lang ab 0x08006000 und reicht damit 8 KiB über
   das Flash hinaus (C-Fund F-026); das Flash endet bei 0x08080000.
   Der Stapel liegt an der Obergrenze des RAM 0x20020000; die obersten
   32 KiB (0x20018000-0x2001FFFF) sind CCM, dorthin kann DMA nicht
   übertragen (geprüft durch spi_dma::dma_capable). */

MEMORY
{
  FLASH (rx) : ORIGIN = 0x08000000, LENGTH = 512K
  RAM (rwx)  : ORIGIN = 0x20000000, LENGTH = 128K
}
_stext = 0x08006000;
