#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Misst alle DShot-Betriebsarten der Black Pill mit `firmware/f411/examples/dshot_test.rs`. Rund 60 s."""
import serial,glob,time,subprocess,re
def port():
    for _ in range(50):
        p=[x for x in glob.glob('/dev/serial/by-id/*') if 'DShot' in x]
        if p:
            try: return serial.Serial(p[0],115200,timeout=1)
            except Exception: pass
        time.sleep(.1)
def ask(s,c):
    try: s.reset_input_buffer(); s.write(c); return s.readline().decode().strip()
    except Exception as e: return 'weg'
for kind in ('timer','burst','port'):
    for proto in (150,300,600):
        for t in 'nt':
            if kind=='burst' and t=='t': continue
            s=port(); a=ask(s,f'{kind} {proto} {t}\n'.encode()); s.close(); time.sleep(1.2)
            s=port(); ask(s,b'?\n')
            cmd=['python3','hil/dshot_check.py','--protocol',str(proto),'--windows','3']
            if t=='t': cmd.append('--inverted')
            if kind=='port': cmd+=['--high','0.3333,0.6667']
            r=subprocess.run(cmd,capture_output=True,text=True)
            print(f'== {kind} {proto} {t} {a} rc={r.returncode} | {ask(s,b"?"+chr(10).encode())}'); s.close()
            L=[l for l in r.stdout.splitlines() if l.startswith(('PASS','FAIL'))]
            print('  PASS',sum(l.startswith('PASS') for l in L),'FAIL',sum(l.startswith('FAIL') for l in L))
            for l in [l for l in L if l.startswith('FAIL')][:4]: print('  ',l[:170])
            if r.stderr: print(r.stderr[-300:])
