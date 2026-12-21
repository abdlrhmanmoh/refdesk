"""Generate an isolated, repeatable mixed-size board. Requires Python + Pillow.
Usage: python3 examples/stress.py /tmp/bench 5000 target/release/refdesk
"""
import sys, json, subprocess, time, resource, zipfile
from pathlib import Path
from PIL import Image, ImageDraw, ImageOps

root = Path(sys.argv[1]).resolve()
n = int(sys.argv[2])
bin = Path(sys.argv[3]).resolve()
source = root/'source'
source.mkdir(parents=True)
project = root/'Scale.refdesk'
base = Image.open(Path(__file__).with_name('camera.png')).convert('RGB')
sizes = [(480,320),(800,600),(600,800),(1024,768),(1440,900),(2040,3154),(3840,2160)]
bases = [ImageOps.fit(base, size) for size in sizes]
start = time.perf_counter()
for i in range(n):
    idx = 6 if i%100==0 else 5 if i%20==0 else i%5
    im = bases[idx].copy()
    paint = ImageDraw.Draw(im)
    paint.rectangle((0,0,im.width,52), fill=(i*7%256,i*23%256,i*157%256))
    paint.text((14,13), f'Ref {i:05d}', fill='white', font_size=22)
    folder=source/f'part-{i//500:03d}'
    folder.mkdir(exist_ok=True)
    ext = 'webp' if i%103==7 else 'png' if i%31==3 else 'jpg'
    im.save(folder/f'{i:05d}.{ext}',quality=85)
    if (i+1)%1000==0: print('generated',i+1,flush=True)
print('generation seconds',round(time.perf_counter()-start,2),flush=True)
start=time.perf_counter()
subprocess.run([bin,'build',project,source],check=True)
print('import seconds', round(time.perf_counter()-start,2),'peak RSS MiB',round(resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss/1024,1),flush=True)
with zipfile.ZipFile(project) as z:
    manifest = json.loads(z.read('board.json'))
    assert manifest['format']=='refdesk/1' and len(manifest['items'])==n
    for i, entry in enumerate(manifest['items']):
        original=source/f'part-{i//500:03d}'/entry['name']
        assert z.read('images/'+entry['asset']) == original.read_bytes()
print('All',n,'assets byte-identical and accessible offline')
