# Nur lesen: Drehzahlen, ungueltige Antworten, Motorwerte, Last. motor_rpm_log.py <serie> <s> <csv>
import sys,struct,time
sys.path.insert(0, __file__.rsplit('/', 1)[0])
from msp_flight import Board
b=Board(sys.argv[1]); t0=time.monotonic(); last=None; n=0
with open(sys.argv[3],'w') as f:
    f.write('t,arm,locks,m1,m2,m3,m4,r1,r2,r3,r4,i1,i2,i3,i4,thr,a1,gx,gy,gz,mv,zyklus,last\n')
    while time.monotonic()-t0<float(sys.argv[2]):
        arm,locks=b.state(); m=b.motors(); d=b.msp(139); k=d[0]
        e=[struct.unpack_from('<IHBHHH',d,1+13*i) for i in range(k)]
        rc=struct.unpack('<8H',b.msp(105)[:16]); g=struct.unpack('<9h',b.msp(102)[:18])[3:6]
        if n%5==0: an=b.msp(110); mv=struct.unpack('<H',an[7:9])[0]*10; st=b.msp(150); zyk=struct.unpack_from('<H',st,0)[0]; load=struct.unpack_from('<H',st,11)[0]
        n+=1; t=round(time.monotonic()-t0,3)
        f.write(','.join(map(str,(t,int(arm),hex(locks),*m[:4],*[x[0] for x in e],*[x[1] for x in e],rc[3],rc[4],*g,mv,zyk,load)))+'\n'); f.flush()
        s=(arm,locks,mv>1500)
        if s!=last: print(t,arm,hex(locks),m[:4],[x[:2] for x in e],mv,load,flush=True); last=s
