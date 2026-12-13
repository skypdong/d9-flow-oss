/** Reads and writes the ZIP packages used by the local Excel chart tool. */
export const workbookUploadMiB = 20
const mib = 1024 * 1024
export const workbookUploadBytes = workbookUploadMiB * mib
const maxPartBytes = 24 * mib
const maxEntries = 4096
const zip = {
  end: 0x06054b50, central: 0x02014b50, local: 0x04034b50,
  endSize: 22, centralSize: 46, localSize: 30, maxComment: 65_535,
  stored: 0, deflated: 8, encrypted: 1,
}
const invalidZip = 'This file is not a supported Excel workbook. Save it as .xlsx and try again.'
type Entry = { flags: number; method: number; crc: number; compressed: number; expanded: number; offset: number }
type PackedPart = { path: string; method: number; crc: number; expanded: number; content: Blob }

/**
 * Locates the directory without inflating entries unrelated to the selected worksheet.
 */
function readDirectory(archive: DataView): { offset: number; entries: Map<string, Entry> } {
  const u16 = (offset: number) => archive.getUint16(offset, true)
  const u32 = (offset: number) => archive.getUint32(offset, true)
  const last = archive.byteLength - zip.endSize
  const first = Math.max(0, last - zip.maxComment)
  let footer = last
  while (footer >= first && (u32(footer) !== zip.end || footer + zip.endSize + u16(footer + 20) !== archive.byteLength)) footer--
  if (footer < first) throw new Error(invalidZip)
  const count = u16(footer + 10)
  const size = u32(footer + 12)
  const offset = u32(footer + 16)
  if (!count || count > maxEntries || u16(footer + 4) || u16(footer + 6) ||
      u16(footer + 8) !== count || offset + size > footer) throw new Error(invalidZip)
  const decoder = new TextDecoder()
  const entries = new Map<string, Entry>()
  let cursor = offset
  for (let index = 0; index < count; index++) {
    if (cursor + zip.centralSize > offset + size || u32(cursor) !== zip.central) throw new Error(invalidZip)
    const nameLength = u16(cursor + 28)
    const next = cursor + zip.centralSize + nameLength + u16(cursor + 30) + u16(cursor + 32)
    if (next > offset + size || u16(cursor + 34)) throw new Error(invalidZip)
    const name = decoder.decode(new Uint8Array(archive.buffer, cursor + zip.centralSize, nameLength))
    if (!name || entries.has(name)) throw new Error(invalidZip)
    entries.set(name, {
      flags: u16(cursor + 8), method: u16(cursor + 10),
      crc: u32(cursor + 16), compressed: u32(cursor + 20), expanded: u32(cursor + 24), offset: u32(cursor + 42),
    })
    cursor = next
  }
  return { offset, entries }
}

/**
 * Uses the browser's decompressor and bounds the actual output by the declared part size.
 */
async function inflatePart(data: Blob, expected: number): Promise<Uint8Array> {
  const output = new Uint8Array(expected)
  const stream = data.stream().pipeThrough(new DecompressionStream('deflate-raw')).getReader()
  let offset = 0
  try {
    while (true) {
      const { done, value } = await stream.read()
      if (done) break
      if (offset + value.length > expected) throw new Error(invalidZip)
      output.set(value, offset)
      offset += value.length
    }
    if (offset !== expected) throw new Error(invalidZip)
    return output
  } finally {
    await stream.cancel().catch(() => undefined)
    stream.releaseLock()
  }
}

/**
 * Opens one workbook locally and reads only requested, bounded ZIP parts into memory.
 */
export async function openWorkbookParts(file: File) {
  if (file.size > workbookUploadBytes) throw new Error('Choose an Excel workbook up to ' + workbookUploadMiB + ' MB.')
  const buffer = await file.arrayBuffer()
  const archive = new DataView(buffer)
  const directory = readDirectory(archive)
  const decoder = new TextDecoder('utf-8', { fatal: true })

  /**
   * Locates the original compressed bytes without decoding unrelated binary or XML parts.
   */
  function compressedPart(path: string, entry: Entry): PackedPart {
    const { offset, compressed, expanded, flags, method, crc } = entry
    if ((flags & zip.encrypted) || offset + zip.localSize > directory.offset ||
        archive.getUint32(offset, true) !== zip.local || archive.getUint16(offset + 8, true) !== method) throw new Error(invalidZip)
    const start = offset + zip.localSize + archive.getUint16(offset + 26, true) + archive.getUint16(offset + 28, true)
    if (start + compressed > directory.offset || (method === zip.stored && compressed !== expanded)) throw new Error(invalidZip)
    if (method !== zip.stored && method !== zip.deflated) throw new Error(invalidZip)
    return { path, crc, method, expanded, content: file.slice(start, start + compressed) }
  }

  return {
    /**
     * Reads one requested XML part under the existing expanded-size limit.
     */
    async read(path: string): Promise<string> {
      const entry = directory.entries.get(path)
      if (!entry) throw new Error(invalidZip)
      if (entry.expanded > maxPartBytes) throw new Error('A worksheet or workbook section is too large to preview.')
      const part = compressedPart(path, entry)
      if (part.method === zip.stored) return decoder.decode(await part.content.arrayBuffer())
      if (typeof DecompressionStream !== 'function') throw new Error('Open this tool in a browser that supports Excel file decompression.')
      return decoder.decode(await inflatePart(part.content, part.expanded))
    },
    /**
     * Writes a new archive using the original bytes for entries outside the replacement map.
     */
    async replace(replacements: Map<string, string>, type: string): Promise<Blob> {
      for (const path of replacements.keys()) {
        if (!directory.entries.has(path)) throw new Error(invalidZip)
      }
      const parts = []
      for (const [path, entry] of directory.entries) {
        const replacement = replacements.get(path)
        parts.push(replacement === undefined ? compressedPart(path, entry) : await compressPart(path, replacement))
      }
      return packWorkbook(parts, type)
    },
  }
}

const classicZipMax = 0xffff_ffff
const zipVersion = 20
const utf8Flag = 0x0800
const dosEpoch = 0x0021
const crcPolynomial = 0xedb8_8320
const crcTable = Uint32Array.from({ length: 256 }, (_, seed) => {
  let byte = seed
  for (let bit = 0; bit < 8; bit++) byte = (byte >>> 1) ^ ((byte & 1) ? crcPolynomial : 0)
  return byte
})

/**
 * Calculates the checksum recorded in both headers of a generated ZIP part.
 */
function checksum(bytes: Uint8Array) {
  let crc = classicZipMax
  for (const byte of bytes) crc = (crc >>> 8) ^ crcTable[(crc ^ byte) & 0xff]
  return (crc ^ classicZipMax) >>> 0
}

/**
 * Calculates the ZIP checksum and compresses XML, while storing already encoded media bytes.
 */
async function compressPart(path: string, value: string | Blob): Promise<PackedPart> {
  if (value instanceof Blob) {
    const bytes = new Uint8Array(await value.arrayBuffer())
    return { path, method: zip.stored, crc: checksum(bytes), expanded: bytes.length, content: value }
  }
  const raw = new TextEncoder().encode(value)
  const stream = new Blob([raw]).stream().pipeThrough(new CompressionStream('deflate-raw'))
  return { path, method: zip.deflated, crc: checksum(raw), expanded: raw.length, content: await new Response(stream).blob() }
}

/**
 * Packages generated worksheet XML and embedded media in one ZIP archive.
 */
export async function workbookArchive(parts: ReadonlyArray<readonly [string, string | Blob]>, type: string): Promise<Blob> {
  const packed = []
  for (const [path, value] of parts) packed.push(await compressPart(path, value))
  return packWorkbook(packed, type)
}

/**
 * Writes headers around both new and retained ZIP parts.
 */
function packWorkbook(parts: PackedPart[], type: string): Blob {
  const encoder = new TextEncoder()
  const files: BlobPart[] = []
  const central: ArrayBuffer[] = []
  let offset = 0
  let directorySize = 0
  for (const { path, method, crc, expanded, content } of parts) {
    const name = encoder.encode(path)
    const local = new DataView(new ArrayBuffer(zip.localSize + name.length))
    local.setUint32(0, zip.local, true)
    local.setUint16(4, zipVersion, true)
    local.setUint16(6, utf8Flag, true)
    local.setUint16(8, method, true)
    local.setUint16(12, dosEpoch, true)
    local.setUint32(14, crc, true)
    local.setUint32(18, content.size, true)
    local.setUint32(22, expanded, true)
    local.setUint16(26, name.length, true)
    new Uint8Array(local.buffer, zip.localSize).set(name)

    const entry = new DataView(new ArrayBuffer(zip.centralSize + name.length))
    entry.setUint32(0, zip.central, true)
    entry.setUint16(4, zipVersion, true)
    new Uint8Array(entry.buffer, 6, 24).set(new Uint8Array(local.buffer, 4, 24))
    entry.setUint32(42, offset, true)
    new Uint8Array(entry.buffer, zip.centralSize).set(name)

    files.push(local.buffer, content)
    central.push(entry.buffer)
    offset += local.byteLength + content.size
    directorySize += entry.byteLength
    if (offset + directorySize > classicZipMax) throw new Error('The generated workbook is too large to export.')
  }
  const end = new DataView(new ArrayBuffer(zip.endSize))
  end.setUint32(0, zip.end, true)
  end.setUint16(8, parts.length, true)
  end.setUint16(10, parts.length, true)
  end.setUint32(12, directorySize, true)
  end.setUint32(16, offset, true)
  return new Blob([...files, ...central, end.buffer], { type })
}
