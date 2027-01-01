import sys,time
sys.path.insert(0,'hil'); sys.path.insert(0,sys.argv[1])
import bpcli, dshot_check as d
s=bpcli.s
s.write(b'#'); time.sleep(.3); s.read(9999); bpcli.cmd('')
for c in ("resource MOTOR 1 A08","resource MOTOR 2 A09","resource MOTOR 3 A10","resource MOTOR 4 B00",
          "timer A08 AF1","timer A09 AF1","timer A10 AF1","timer B00 AF2","dma pin A08 0","dma pin A09 0","dma pin A10 0","dma pin B00 0",
          "set dshot_bidir = ON","set motor_pwm_protocol = DSHOT"+sys.argv[2]): bpcli.cmd(c)
print(bpcli.cmd("resource").strip()); print(bpcli.cmd("get dshot_bi").strip())
def shot(title):
    bufs=d.measure(24_000_000,2); out=[]
    for ch in range(4):
        fr=[f for b in bufs for f in d.frames(b,ch,24_000_000,d.BIT_US[PROTO],True)]
        out.append((len(fr), sorted({f.value for f in fr}), all(f.ok for f in fr)))
        edges=sum(d._transitions(b,ch) for b in bufs)
        out[-1]+= (edges,)
    print(f"{title:28s}", out)
PROTO=int(sys.argv[2])
shot("vor dem Auftrag")
print(bpcli.cmd("motor_test 5 100").strip()); print(bpcli.cmd("motor_test 1 201").strip()); shot("nach abgelehnten")
for m,v in ((1,48),(2,100),(3,150),(4,200)):
    print(bpcli.cmd(f"motor_test {m} {v}",.1).strip()); time.sleep(.2); shot(f"Motor {m} Wert {v}")
print(bpcli.cmd("motor_test 1 100",.1).strip()); time.sleep(2.3); shot("2,3 s danach")
print(bpcli.cmd("motor_test 2 100",.1).strip()); print(bpcli.cmd("motor_test stop",.1).strip()); shot("nach stop")

bpcli.s.reset_input_buffer(); print(bpcli.cmd("motor_test 2 100",.1).strip()); t=time.time(); print(bpcli.cmd("uptime_ms").strip())
bufs=d.measure(24_000_000,3)
for r in d.check(bufs,24_000_000,PROTO,inverted=True,high=(1/3,2/3)): print("PASS" if r[1] else "FAIL",*r[:1],r[3])
