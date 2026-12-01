import numpy as np, sys, trimesh, glob, os
from trimesh.ray.ray_pyembree import RayMeshIntersector
from PIL import Image
d0=sys.argv[1]; out=sys.argv[2]
parts=sorted(glob.glob(os.path.join(d0,'parts','*.stl')))
ms=[trimesh.load(p) for p in parts]
cols=np.array([[230,90,70],[70,140,220],[90,180,90],[220,170,50],[160,100,200],[60,190,190]])
# exploded: offset each piece by its cell index
V=[];C=[]
import re
for p,m in zip(parts,ms):
    ix,iy,iz=map(int,re.findall(r'x(\d)y(\d)z(\d)',p)[0])
    t=m.triangles+np.array([ix*25,iy*25,iz*25]); V.append(t); C.append(np.repeat(cols[[(ix+2*iy+3*iz)%6]],len(t),0))
T=np.concatenate(V); C=np.concatenate(C)
mesh=trimesh.Trimesh(T.reshape(-1,3),np.arange(len(T)*3).reshape(-1,3),process=False); R=RayMeshIntersector(mesh); N=mesh.face_normals
lo,hi=T.reshape(-1,3).min(0),T.reshape(-1,3).max(0); c=(lo+hi)/2; span=np.linalg.norm(hi-lo)*0.95
def shot(dirv,W=900,H=600):
    d=np.array(dirv,float); d/=np.linalg.norm(d); u=np.array([0,0,1.]); r=np.cross(d,u); r/=np.linalg.norm(r); u=np.cross(r,d)
    X,Y=np.meshgrid((np.arange(W)-W/2)/W*span,-(np.arange(H)-H/2)/W*span)
    O=(c-d*2000+X[...,None]*r+Y[...,None]*u).reshape(-1,3)
    tri=R.intersects_first(O,np.tile(d,(len(O),1)))
    img=np.full((len(O),3),255,np.uint8); h=tri>=0
    L=np.array([.4,-.5,.75]); L/=np.linalg.norm(L); sh=(0.35+0.65*np.abs(N[tri[h]]@L))[:,None]
    img[h]=(C[tri[h]]*sh).astype(np.uint8); return img.reshape(H,W,3)
Image.fromarray(np.hstack([shot([-1,1.3,-.8]),shot([1,-1.3,-.8])])).save(out)
