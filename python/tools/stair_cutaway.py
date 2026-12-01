import numpy as np, sys, trimesh
from trimesh.ray.ray_pyembree import RayMeshIntersector
from PIL import Image
f=sys.argv[1]
dt=np.dtype([('n','<f4',3),('v','<f4',(3,3)),('a','<u2')])
n=int(np.fromfile(f,'<u4',1,offset=80)[0]); t=np.memmap(f,dt,'r',offset=84,shape=(n,))
V=np.asarray(t['v']).reshape(-1,3).astype(np.float64)
m=trimesh.Trimesh(V,np.arange(len(V)).reshape(-1,3),process=False,validate=False); N=m.face_normals; R=RayMeshIntersector(m)
d=np.array([-0.35,-1,-0.25]); d/=np.linalg.norm(d)
W,H=500,900; xs=np.linspace(-2.5,7,W); zs=np.linspace(19,-0.5,H)
X,Z=np.meshgrid(xs,zs); O=np.stack([X+1.2,np.full_like(X,-5.7),Z+0.8],-1).reshape(-1,3)
tri=R.intersects_first(O,np.tile(d,(len(O),1)))
img=np.full(len(O),255,np.uint8); h=tri>=0
L=np.array([.4,.6,.7]); L/=np.linalg.norm(L)
img[h]=(50+180*np.abs(N[tri[h]]@L)).astype(np.uint8)
Image.fromarray(img.reshape(H,W)).save(sys.argv[2])
