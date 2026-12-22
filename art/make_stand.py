"""mimi_hello (подмигивает) -> mimi_stand (оба глаза открыты и одинаковы): стойка для живой Mimi.
Правый глаз рисунка очищается от зрачка, увеличенного вбок, левый — его точное зеркало, зрачки общие.
Запуск из корня: python art/make_stand.py [лист.png]"""
from PIL import Image, ImageDraw, ImageFilter
import math, sys
SK=(236,191,157); INK=(6,6,8,255); WH=(253,245,238,255); IR=(58,35,37,255); BR=(128,76,58,255)
Z=6
def curve(p0,p1,p2,n=24): return [((1-t)**2*p0[0]+2*(1-t)*t*p1[0]+t*t*p2[0],(1-t)**2*p0[1]+2*(1-t)*t*p1[1]+t*t*p2[1]) for t in [i/n for i in range(n+1)]]
# правый глаз в единицах «высота рисунка 500»
WHITE=curve((85.2,80.6),(87.0,74.6),(94.0,71.8))+curve((94.0,71.8),(101.0,70.6),(103.0,76.6))+curve((103.0,76.6),(102.8,82.0),(100.8,86.8))+curve((100.8,86.8),(95.0,88.0),(88.8,87.4))+curve((88.8,87.4),(86.0,86.0),(85.2,80.6))
LASH=curve((84.2,81.4),(85.0,70.6),(96.0,68.2))+[(100.2,65.4),(99.8,68.8)]+curve((99.8,68.8),(104,70.2),(108.6,72.0))+curve((108.6,72.0),(105.6,75.2),(103.4,79.4))+curve((103.4,79.4),(102.8,84.0),(101.6,87.4))+[(100.6,87.0)]+curve((100.6,87.0),(102.4,81.0),(101.8,76.8))+curve((101.8,76.8),(100.0,71.8),(94.6,72.8))+curve((94.6,72.8),(88.0,74.4),(85.2,81.2))
C=(94.6,79.4)
# Голова на рисунке наклонена (брови, нос и рот идут под углом), поэтому левый глаз ниже правого,
# а его зеркало довёрнуто на двойной наклон. Уже — потому что лицо повёрнуто в сторону.
TILT=4.0; LK=0.86; LC=(60.0,82.0)
def mir(p):
    a=math.radians(-2*TILT); x,y=-(p[0]-C[0]),p[1]-C[1]; x,y=x*math.cos(a)-y*math.sin(a),x*math.sin(a)+y*math.cos(a)
    return (LC[0]+x*LK,LC[1]+y)
# зрачок чуть ближе к носу: тогда взгляд сходится на смотрящем, а не расходится в стороны
IN=1.0; RX,RY=6.3,8.3
# рука с «V» — отдельным слоем, иначе при взмахе она тянет за собой волосы
HAND=[(108+x/7,40+y/7) for x,y in [(60,150),(90,115),(120,133),(150,198),(165,220),(180,198),(184,82),(214,64),(250,80),(242,206),(264,226),(274,256),(305,270),(303,300),(287,357),(255,350),(215,373),(190,387),(75,404),(57,387),(66,350),(122,336),(128,292),(92,247),(60,182)]]
HAIR=(113,77,65)
def cut_hand(im,k):
    """вырезать руку: слой с рукой и рисунок с волосами на её месте"""
    import numpy as np
    m=Image.new('L',(im.width*4,im.height*4),0); ImageDraw.Draw(m).polygon([(a*k*4,b*k*4) for a,b in HAND],fill=255); m=m.resize(im.size,Image.LANCZOS)
    a=np.asarray(im).astype(float); mk=np.asarray(m)/255.0; h=np.array(HAIR,float); v=np.array(INK[:3],float)-h
    d=a[...,:3]-h; t=np.clip((d@v)/(v@v),0,1); off=np.abs(d-t[...,None]*v).max(-1)
    on_line=off<26  # цвет между волосами и контуром: это край контура, а не кожа
    al=np.where(on_line,np.clip(t*1.15,0,1),1.0)*mk*(a[...,3]/255)
    out=a.copy(); out[...,:3]=np.where(on_line[...,None],np.array(INK[:3],float),a[...,:3]); out[...,3]=al*255
    hand=Image.fromarray(out.round().astype('uint8'),'RGBA')
    big=Image.new('RGBA',(im.width*4,im.height*4),(0,0,0,0)); g=ImageDraw.Draw(big); T=lambda pts:[(x*k*4,y*k*4) for x,y in pts]
    edge=[(147.0,74.6),(145.6,82.0),(143.0,90.0)]  # край волос за согнутыми пальцами
    g.polygon(T([(110,48),(128,44),(152,44),(147.0,74.6),(145.6,82.0),(144.0,93.0),(134.0,100.0),(110,100)]),fill=HAIR+(255,)); g.line(T(edge),fill=INK,width=int(1.7*k*4))
    g.line(T([(132.0,99.5),(136.0,95.2),(140.0,92.4),(145.0,90.6),(151.0,89.8)]),fill=INK,width=int(2.6*k*4),joint='curve')  # край рукава под запястьем
    fill=big.resize(im.size,Image.LANCZOS); wide=m.filter(ImageFilter.MaxFilter(3))
    base=im.copy(); base.paste(fill,(0,0),wide); return base,hand
def make(src,dst):
    im=Image.open(src).convert('RGBA'); k=im.height/500
    x0,y0,x1,y1=40,54,113,104
    box=tuple(round(v*k) for v in (x0,y0,x1,y1)); crop=im.crop(box); al=crop.getchannel('A')
    big=crop.resize((crop.width*Z,crop.height*Z),Image.LANCZOS); S=k*Z
    T=lambda pts:[((a-box[0]/k)*S,(b-box[1]/k)*S) for a,b in pts]
    d=ImageDraw.Draw(big)
    # стереть оба исходных глаза, не трогая волосы и румянец
    d.polygon(T([(50.6,79.5),(56,77.5),(64,79),(68.5,86),(68.5,90.2),(62,90.2),(58,87.4),(52.6,89.2),(48.9,88.2),(48.6,83.2)]),fill=SK+(255,))
    d.polygon(T([(83.2,82),(83.4,76),(88,69),(95,66.4),(101,63.8),(101.4,67.6),(110.0,70.6),(109.4,73.4),(104.6,79.6),(103,85),(103,86.6),(102.6,89.2),(90,89.6),(85,87.8)]),fill=SK+(255,))
    d.ellipse(T([(52.6,63.6)])+T([(66.0,77.0)]),fill=SK+(255,))  # бровь подмигивания опущена: стереть и поднять
    d.ellipse(T([(56.2,62.6)])+T([(62.8,68.4)]),fill=INK)
    for f,c,side in ((lambda p:p,C,-1),(mir,LC,1)):
        w=[f(p) for p in WHITE]; m=Image.new('L',big.size,0); ImageDraw.Draw(m).polygon(T(w),fill=255)
        eye=Image.new('RGBA',big.size,WH); e=ImageDraw.Draw(eye); cx,cy=c[0]+side*IN,c[1]; rx,ry=RX*(1 if side<0 else .93),RY
        E=lambda a,b,q,r: T([(a,b)])+T([(q,r)])
        e.ellipse(E(cx-rx-.8,cy-ry-.8,cx+rx+.8,cy+ry+.8),fill=INK)
        e.ellipse(E(cx-rx,cy-ry,cx+rx,cy+ry),fill=IR)
        e.chord(E(cx-rx+.6,cy-ry+2,cx+rx-.6,cy+ry-.5),35,145,fill=BR)
        e.ellipse(E(cx-3.9,cy-4.4,cx-.9,cy-1.4),fill=WH)
        big.paste(eye,(0,0),m)
        d.polygon(T([f(p) for p in LASH]),fill=INK)
        d.line(T([f(p) for p in curve((90.6,87.6),(95.5,88.8),(101.0,87.0))]),fill=INK,width=int(S*.9))
        for a in (91.6,96.4): q=f((a,89.0)); d.ellipse(E(q[0]-.7,q[1]-1.2,q[0]+.7,q[1]+1.0),fill=INK)
    out=big.resize(crop.size,Image.LANCZOS); out.putalpha(al); im.paste(out,box[:2]); full=im.copy(); base,hand=cut_hand(im,k)
    base.save(dst,optimize=True); hand.save(dst.replace('.png','_hand.png'),optimize=True); return full
if __name__=='__main__':
    a=make('apps/mimi/assets/img/mimi_hello.png','apps/mimi/assets/img/mimi_stand.png')
    b=make('installer/assets/img/mimi_hello.png','installer/assets/img/mimi_stand.png')
    if len(sys.argv)>1:
        im=Image.open('installer/assets/img/mimi_stand.png'); k=im.height/500; bb=b; c=im.crop((int(100*k),int(30*k),int(182*k),int(125*k)))
        B=b.crop((0,0,329,234)).resize((1100,782),Image.LANCZOS); C1=a.resize((68,187),Image.LANCZOS).crop((0,0,68,50)); C2=C1.transpose(Image.FLIP_LEFT_RIGHT)
        o=Image.new('RGB',(2060,790),(215,205,200)); o.paste(B,(0,0),B)
        for i,c in enumerate((C1,C2)): q=c.resize((544,400),Image.BICUBIC); o.paste(q,(1130,i*395),q)
        q=c.resize((345,400),Image.LANCZOS); o.paste((90,200,120),(1700,0,2060,790)); o.paste(q,(1705,0),q); q=Image.open('installer/assets/img/mimi_stand_hand.png').crop((int(100*k),int(30*k),int(182*k),int(125*k))).resize((345,400),Image.LANCZOS); o.paste(q,(1705,390),q); o.save(sys.argv[1])
