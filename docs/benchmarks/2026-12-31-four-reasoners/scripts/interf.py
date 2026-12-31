import json,glob,os,statistics as S
F=os.path.expanduser('~/rustdl/sweeps/cmp4/')
for x in 'RKHM':
    r=[];w=[];flip=[]
    for p in glob.glob(F+f'interf2/{x}/raw/*.meta'):
        a,b=json.load(open(F+f'cmp4/{x}/raw/'+os.path.basename(p))),json.load(open(p)); n=os.path.basename(p)[:-5]
        if (a['rc']==124)!=(b['rc']==124): flip.append((n,a['wall'],b['wall']))
        if 124 not in (a['rc'],b['rc']) and a['user']+a['sys']>0.5: r.append((b['user']+b['sys'])/(a['user']+a['sys'])); w.append(b['wall']/a['wall'])
    q=S.quantiles(r,n=10); print(x,len(r),'files; CPU six/alone median',round(S.median(r),3),'10-90%',round(q[0],2),round(q[-1],2),'| wall median',round(S.median(w),3),'| timeout changed',flip)
