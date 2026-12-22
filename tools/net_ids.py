"""Список сетевых карт, драйверы которых уже лежат в образе: установщик по нему говорит, заработает ли сеть.
7z e -oINF D:\\MimiOS-build\\work\\install.wim "Windows/INF/*.inf"  →  python net_ids.py INF
Пересобрать, если в образе поменялись драйверы."""
import glob, os, re, sys
ids = set(); n = 0
for f in glob.glob(os.path.join(sys.argv[1], '*.inf')):
    b = open(f, 'rb').read()
    t = b.decode('utf-16', 'ignore') if b[:2] in (b'\xff\xfe', b'\xfe\xff') else b.decode('latin1')
    if not re.search(r'(?im)^\s*Class\s*=\s*"?Net"?\s*(;.*)?$', t): continue
    t = re.sub(r'(?m)^\s*;.*$', '', t)
    s = {x.upper()[4:] for x in re.findall(r'(?i)PCI\\VEN_[0-9A-F]{4}&DEV_[0-9A-F]{4}(?:&SUBSYS_[0-9A-F]{8})?(?:&REV_[0-9A-F]{2})?', t)}
    ids |= s; n += bool(s)
short = {i for i in ids if i.count('&') == 1}
ids = {i for i in ids if i in short or '&'.join(i.split('&')[:2]) not in short}
out = os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'installer', 'assets', 'net_ids.txt')
open(out, 'w', newline='\n').write('\n'.join(sorted(ids)) + '\n')
print(n, 'inf,', len(ids), 'ids')
