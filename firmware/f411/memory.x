/* Speicherlayout STM32F411 (geprüfte Grundlage, T-405).
   Der Konfigurationsbereich 0x08004000-0x08007FFF (FLASH_CONFIG im
   Original-Linkerskript) bleibt leer: Vektortabelle in 0x08000000,
   Firmware ab _stext = 0x08008000. Der F411 hat kein CCM; der
   Stapel liegt im RAM, also an dessen Obergrenze 0x20020000
   (Standardwert von cortex-m-rt: _stack_start = _ram_end). */

MEMORY
{
  FLASH (rx) : ORIGIN = 0x08000000, LENGTH = 512K
  RAM (rwx)  : ORIGIN = 0x20000000, LENGTH = 128K
}
_stext = 0x08008000;
