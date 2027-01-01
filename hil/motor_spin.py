#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Dreht Motoren einzeln kurz an (`motor_test`, Firmware mit `pilot-diag`) und misst dabei Spannung und Strom.

GEFAHR: nur ohne Propeller, mit festgelegtem Modell und mit ausdrücklicher Freigabe für diesen Lauf.

Aufruf: python3 hil/motor_spin.py <Seriennummer> <Wert 48 bis 200> <Motor> [<Motor> ...]
"""
import serial,glob,time,re,sys
SERIAL=sys.argv[1]; VALUE=int(sys.argv[2]); MOTORS=[int(x) for x in sys.argv[3:]]
s=serial.Serial(glob.glob(f'/dev/serial/by-id/*{SERIAL}*')[0],115200,timeout=.05,write_timeout=2)
def q(c,t=2):
    s.write(c.encode()+b'\n'); b=b''; t0=time.time()
    while time.time()-t0<t and not b.endswith(b'# '): b+=s.read(4096)
    return b.decode(errors='replace')
def v():
    a=q('adc_stats'); return {k:int(re.search(k+r' = (\d+)',a)[1]) for k in('battery_raw','current_raw','vref_mv','core_c')}
def volt(a): return a['battery_raw']*a['vref_mv']/4095*11/1000
s.write(b'#'); time.sleep(.5); s.read(999)
a=v(); print('Ruhe',a,f'{volt(a):.2f} V'); st=q('status'); print(*[l.strip() for l in st.splitlines() if l.startswith(('Voltage','System Up','CPU'))],sep=' | ')
if not 3.2<volt(a)<4.6: s.write(b'exit noreboot\n'); sys.exit('Spannung nicht plausibel, Motoren nicht gestartet')
try:
    print('Nullsignal:',q('motor_test 1 48').split('\n')[1].strip()); q('motor_test stop'); time.sleep(3)
    for m in MOTORS:
        print(time.strftime('%H:%M:%S'),'Motor',m,q(f'motor_test {m} {VALUE}').split('\n')[1].strip(),end=' ')
        lo=9;cur=0;t=time.time()
        while time.time()-t<1.6:
            a=v(); lo=min(lo,volt(a)); cur=max(cur,a['current_raw']); time.sleep(.1)
        q('motor_test stop'); print(f'tiefste Spannung {lo:.2f} V, Strom roh max {cur}'); time.sleep(3)
finally:
    q('motor_test stop')
    a=v(); print('Ende',a,f'{volt(a):.2f} V'); print(*[l.strip() for l in q('status').splitlines() if l.startswith(('System Up','CPU','CONFIG'))],sep=' | '); s.write(b'exit noreboot\n')
