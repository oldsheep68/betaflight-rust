#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Aufzeichnungen von `throttle_step.py` vergleichen: throttle_compare.py <rust.csv> <c.csv>. Braucht numpy."""
import csv,sys
import numpy as np
def load(p):
    R=[]
    for r in csv.DictReader(open(p)):
        try: R.append([float(r['t']),float(r['gas'])]+[float(r[f'm{i}']) for i in range(1,5)]+[float(r[f'r{i}']) for i in range(1,5)]+[float(r['mv'])])
        except (TypeError,ValueError): pass
    return np.array(R)
for name,p in (('Rust',sys.argv[1]),('C   ',sys.argv[2])):
    R=load(p); arm=R[:,2:6].max(1)>1000; i0,i1=np.flatnonzero(arm)[[0,-1]]; R=R[i0:i1+1]
    dt=.005; t=np.arange(R[0,0],R[-1,0],dt); X=np.stack([np.interp(t,R[:,0],R[:,k]) for k in range(1,11)],1)
    gas,m,r,mv=X[:,0],X[:,1:5],X[:,5:9],X[:,9]
    print(f'== {name} {t[-1]-t[0]:.0f} s, Spannung {np.median(mv[mv>2000]):.0f} mV, Messabstand {np.median(np.diff(R[:,0]))*1000:.1f} ms')
    # Gas -> mittlerer Motorwert: Verzoegerung ueber Ableitungen
    dg=np.gradient(gas); dm=np.gradient(m.mean(1)); dr=np.gradient(r.mean(1))
    def lag(a,b,n=30):
        c=[np.corrcoef(a[:len(a)-k or None],b[k:])[0,1] for k in range(n)]; k=int(np.argmax(c)); return k*5,round(c[k],2)
    print(' Verzoegerung Gas->Motor',lag(dg,dm),'ms; Motor->Drehzahl',lag(dm,dr),'ms')
    # Motormodell dr = a0+a1 m+a2 m^2 - r/tau, steigend und fallend getrennt
    for label,sel in (('hoch',1),('runter',-1)):
        best=None
        for d in range(0,8):
            n=len(t)-d-1; M=(m[:n]-1000)/1000; r0=r[d:d+n]/1000; y=(r[d+1:d+1+n]-r[d:d+n])/1000/dt
            a=(np.sign(y)==sel)&(np.abs(y)>20)
            A=np.stack([np.ones(a.sum()),M[a],M[a]**2,-r0[a]],1); c,res,_,_=np.linalg.lstsq(A,y[a],rcond=None)
            e=1-((A@c-y[a])**2).sum()/((y[a]-y[a].mean())**2).sum()
            if best is None or e>best[0]: best=(e,d,c)
        e,d,c=best; f=lambda q:(c[0]+c[1]*q+c[2]*q*q)/c[3]
        print(f'  {label:6}: Zeitkonstante {1000/c[3]:.0f} ms, Totzeit {d*5} ms, Guete {e:.2f}, Endwert k U/min bei Motor 1300/1600/1900: {f(.3):.0f}/{f(.6):.0f}/{f(.9):.0f}')
    # Gasstoesse zeitbasiert
    k=0; T=[]
    while k<len(t)-120:
        if gas[k]<1015 and gas[k+4:k+40].max()>1400 and gas[k+4]>=1015:
            g=gas[k:k+120]; mm=m[k:k+120].mean(1); rr=r[k:k+120].mean(1)
            x=lambda v,a,f:np.argmax(v>=a+(v.max()-a)*f)*5
            tg=x(g,1000,.5); T.append((g.max(),mm.max(),rr.max()/1000,x(mm,mm[0],.5)-tg,x(rr,rr[0],.5)-tg,x(rr,rr[0],.9)-tg,(x(g,1000,.9)-x(g,1000,.1)))); k+=100
        k+=1
    T=np.array(T); print(' Stoesse',len(T)); 
    for q,s in (('bis Halbgas',T[:,0]<1750),('Vollgas',T[:,0]>=1750)):
        if s.any(): print(f'  {q} n={s.sum()}: Gas max %.0f Motor max %.0f Drehzahl max %.1f k | nach Gas-50%%: Motor %.0f ms, Drehzahl 50%% %.0f ms, 90%% %.0f ms | Knueppel 10-90 %.0f ms'%tuple(np.median(T[s],0)))
