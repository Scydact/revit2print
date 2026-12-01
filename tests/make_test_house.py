import trimesh, numpy as np
B=lambda e,c: trimesh.creation.box(extents=e).apply_translation(c)
P=[]
for f in range(3):
    z=f*3
    P+= [B([20,.25,3],[10,0,z+1.5]),B([20,.25,3],[10,12,z+1.5]),B([.25,12,3],[0,6,z+1.5]),B([.25,12,3],[20,6,z+1.5]),
         B([20,12,.2],[10,6,z+3.1]),B([.15,8,2.8],[7,5,z+1.4]),B([1,2,.8],[14,4,z+.4]),B([.01,1,1.2],[10,0.2,z+1.5])]
    # stair: 16 steps
    for s in range(16): P.append(B([1,.28,.17*(s+1)],[17,2+.28*s,z+.17*(s+1)/2]))
P.append(B([20,12,.2],[10,6,-.1]))
m=trimesh.util.concatenate(P); m.apply_scale(1000); m.export('test_house_mm.stl')
