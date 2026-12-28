'use strict';
const { deflateSync } = require('node:zlib');
const crcTable = Uint32Array.from({ length:256 }, (_, value) => {
  for (let i=0;i<8;i++) value = (value >>> 1) ^ ((value & 1) ? 0xedb88320 : 0);
  return value >>> 0;
});
function chunk(name, data) {
  const body = Buffer.concat([Buffer.from(name,'ascii'),data]);
  let crc = 0xffffffff;
  for (const value of body) crc = (crc >>> 8) ^ crcTable[(crc ^ value) & 255];
  const size=Buffer.alloc(4), tail=Buffer.alloc(4);
  size.writeUInt32BE(data.length); tail.writeUInt32BE((crc ^ 0xffffffff) >>> 0);
  return Buffer.concat([size,body,tail]);
}
function png(width,height,index,level) {
  // Synthetic grayscale raster with distinct pixels per asset; compression
  // level zero exercises compressed-byte admission separately from pixel count.
  const header = Buffer.alloc(13);
  header.writeUInt32BE(width,0);header.writeUInt32BE(height,4);
  header[8]=8;header[9]=0;
  const rows=Buffer.alloc((width+1)*height);
  rows[1]=index;
  return Buffer.concat([Buffer.from('89504e470d0a1a0a','hex'),chunk('IHDR',header),
    chunk('IDAT',deflateSync(rows,{level})),chunk('IEND',Buffer.alloc(0))]);
}
module.exports = { png };
