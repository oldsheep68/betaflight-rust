// SPDX-License-Identifier: GPL-3.0-or-later
// Ersatz für core_cm4.h von ARM: gerade so viel, wie die STM32F4-Treiber brauchen, ohne ARM-Befehle.
#pragma once
#define __CORE_CM4_H_GENERIC
#include <stdint.h>
#define __I volatile const
#define __O volatile
#define __IO volatile
#define __IM volatile const
#define __OM volatile
#define __IOM volatile
#define __STATIC_INLINE static inline
#define __STATIC_FORCEINLINE static inline
#define __INLINE inline
#define __ASM __asm
typedef struct { __IO uint32_t CPUID, ICSR, VTOR, AIRCR, SCR, CCR; __IO uint8_t SHP[12]; __IO uint32_t SHCSR, CFSR, HFSR, DFSR, MMFAR, BFAR; } SCB_Type;
typedef struct { __IO uint32_t CTRL, CYCCNT; } DWT_Type;
typedef struct { __IO uint32_t DHCSR, DCRSR, DCRDR, DEMCR; } CoreDebug_Type;
typedef struct { __IO uint32_t ISER[8]; uint32_t r0[24]; __IO uint32_t ICER[8]; uint32_t r1[24]; __IO uint32_t ISPR[8]; uint32_t r2[24]; __IO uint32_t ICPR[8]; uint32_t r3[88]; __IO uint8_t IP[240]; } NVIC_Type;
typedef struct { __IO uint32_t CTRL, LOAD, VAL, CALIB; } SysTick_Type;
extern SCB_Type bf_scb; extern DWT_Type bf_dwt; extern CoreDebug_Type bf_core_debug; extern NVIC_Type bf_nvic; extern SysTick_Type bf_systick;
#define SCB (&bf_scb)
#define DWT (&bf_dwt)
#define CoreDebug (&bf_core_debug)
#define NVIC (&bf_nvic)
#define SysTick (&bf_systick)
#define SCB_AIRCR_VECTKEY_Pos 16
#define SCB_CCR_DIV_0_TRP_Msk 16
static inline void __DSB(void) {}
static inline void __ISB(void) {}
static inline void __DMB(void) {}
static inline void __NOP(void) {}
static inline void __WFI(void) {}
static inline void __disable_irq(void) {}
static inline void __enable_irq(void) {}
static inline uint32_t __get_BASEPRI(void) { return 0; }
static inline void __set_BASEPRI(uint32_t v) { (void)v; }
static inline void __set_BASEPRI_MAX(uint32_t v) { (void)v; }
static inline uint32_t __get_PRIMASK(void) { return 0; }
static inline void __set_PRIMASK(uint32_t v) { (void)v; }
static inline uint32_t __get_IPSR(void) { return 0; }
static inline void NVIC_ClearPendingIRQ(int n) { bf_nvic.ICPR[n >> 5] = 1u << (n & 31); }
static inline void NVIC_EnableIRQ(int n) { bf_nvic.ISER[n >> 5] |= 1u << (n & 31); }
static inline void NVIC_DisableIRQ(int n) { bf_nvic.ISER[n >> 5] &= ~(1u << (n & 31)); }
static inline void NVIC_SetPriority(int n, uint32_t p) { if (n >= 0) bf_nvic.IP[n] = p << 4; }
static inline void NVIC_SystemReset(void) {}
