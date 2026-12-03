#!/bin/bash

cd resources/

for i in disk gpu mem net; do
	cp line-dashed-{template,$i}.svg
	cp line-solid-{template,$i}.svg
done

sed -i 's/#000000/#26a269/g' line-{solid,dashed}-disk.svg
sed -i 's/#000000/#ff0000/g' line-{solid,dashed}-gpu.svg
sed -i 's/#000000/#62a0ea/g' line-{solid,dashed}-mem.svg
sed -i 's/#000000/#dc8add/g' line-{solid,dashed}-net.svg
