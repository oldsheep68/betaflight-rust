/* Speicherlayout STM32F405 (geprüfte Grundlage, T-300).
   Der Konfigurationsbereich 0x08004000-0x08007FFF (FLASH_CONFIG im
   Original-Linkerskript) bleibt leer: Vektortabelle in 0x08000000,
   Firmware ab _stext = 0x08008000. Der Stapel hat das ganze
   CCM für sich (64K), dort liegt sonst nichts. */

MEMORY
{
  FLASH (rx) : ORIGIN = 0x08000000, LENGTH = 1024K
  RAM (rwx)  : ORIGIN = 0x20000000, LENGTH = 128K
  CCM (rwx)  : ORIGIN = 0x10000000, LENGTH = 64K
}
_stext = 0x08008000;
_stack_start = ORIGIN(CCM) + LENGTH(CCM);
_stack_end = ORIGIN(CCM);
