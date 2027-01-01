import glob,serial,sys,time
p=[x for x in glob.glob('/dev/serial/by-id/*') if 'BETAFPV' not in x and 'RP2040' not in x]; assert len(p)==1,p
s=serial.Serial(p[0],115200,timeout=.4,write_timeout=2)
def cmd(c,wait=.4):
    s.write(c.encode()+b'\r\n'); time.sleep(.1); b=b''; t=time.time()
    while time.time()-t<wait or s.in_waiting: b+=s.read(4096)
    return b.decode(errors='replace').replace('\r','')
if __name__=='__main__':
    s.write(b'#'); time.sleep(.3); s.read(9999); cmd('')
    for c in sys.argv[1:]: print(cmd(c))
