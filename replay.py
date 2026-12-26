from pathlib import Path
import os,subprocess,re
for f in sorted(Path('review-815/can').glob('c08*.ofn')):
 if 'lnest' in f.name:continue
 for cap in ['default','1']:
  env=dict(os.environ,RAYON_NUM_THREADS='1')
  if cap=='1':env['RUSTDL_NONSIMPLE_MAX_STATES']=cap
  groups={'sat':[], 'unsat':[], 'note':[]}
  for c in sorted(re.findall(r'Declaration\(Class\(:(\w+)\)\)',f.read_text())):
   p=subprocess.run(['target/ci-net/rustdl','sat',f,'http://ex/#'+c],capture_output=True,env=env,text=True,check=True)
   groups[p.stdout.strip()].append(c)
   if '#712' in p.stderr:groups['note'].append(c)
  print(f.stem,cap,groups)
