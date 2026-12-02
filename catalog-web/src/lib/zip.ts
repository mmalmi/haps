// Store already verified files in a ZIP that Windows Explorer can extract.
// STORE avoids an additional compressor/runtime and ZIP64 is unnecessary at the browser download limit.
const table = Uint32Array.from({ length: 256 }, (_, value) => {
  for (let bit = 0; bit < 8; bit++) value = (value >>> 1) ^ ((value & 1) ? 0xedb88320 : 0)
  return value >>> 0
})

function crc32(data: Uint8Array): number {
  let crc = 0xffffffff
  for (let i = 0; i < data.length; i++) crc = (crc >>> 8) ^ table[(crc ^ data[i]) & 255]
  return (crc ^ 0xffffffff) >>> 0
}

export function buildStoredZip(entries: readonly { path: string; data: Uint8Array }[], mtimeSec: number): Blob {
  const local: BlobPart[] = []
  const directory: Uint8Array<ArrayBuffer>[] = []
  const encoder = new TextEncoder()
  const date = new Date(mtimeSec * 1000)
  const dosDate = (Math.max(1980, Math.min(2107, date.getUTCFullYear())) - 1980) << 9 |
    (date.getUTCMonth() + 1) << 5 | date.getUTCDate()
  const dosTime = date.getUTCHours() << 11 | date.getUTCMinutes() << 5 | (date.getUTCSeconds() >>> 1)
  let offset = 0
  let directorySize = 0
  if (entries.length >= 65535) throw new Error('Too many files for this archive.')
  for (const { path, data } of entries) {
    const name = encoder.encode(path)
    const crc = crc32(data)
    if (name.length >= 65535 || data.length + offset + name.length + 30 >= 0xffffffff)
      throw new Error('File is too large for this archive.')
    // Local file header and central directory share the version-through-filename-length fields.
    const header = new Uint8Array(30 + name.length)
    const fields = new DataView(header.buffer)
    fields.setUint32(0, 0x04034b50, true)
    fields.setUint16(4, 20, true)
    fields.setUint16(6, 0x0800, true) // UTF-8 filenames
    fields.setUint16(10, dosTime, true)
    fields.setUint16(12, dosDate, true)
    fields.setUint32(14, crc, true)
    fields.setUint32(18, data.length, true)
    fields.setUint32(22, data.length, true)
    fields.setUint16(26, name.length, true)
    header.set(name, 30)
    local.push(header, data as BlobPart)
    const record = new Uint8Array(46 + name.length)
    const central = new DataView(record.buffer)
    central.setUint32(0, 0x02014b50, true)
    central.setUint16(4, 20, true)
    record.set(header.subarray(4, 28), 6)
    central.setUint32(42, offset, true)
    record.set(name, 46)
    directory.push(record)
    directorySize += record.length
    offset += header.length + data.length
  }
  const end = new DataView(new ArrayBuffer(22))
  end.setUint32(0, 0x06054b50, true)
  end.setUint16(8, entries.length, true)
  end.setUint16(10, entries.length, true)
  end.setUint32(12, directorySize, true)
  end.setUint32(16, offset, true)
  return new Blob([...local, ...directory, end.buffer], { type: 'application/zip' })
}
