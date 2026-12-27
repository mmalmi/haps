// Verified Haps release manifest reader and browser file/tar downloader.
// Every block is verified against its SHA-256 CID inside the publisher's signed
// payload repository, and every assembled file is verified against its exact
// byte length from the signed `haps.files.v1` manifest.
import { object, parseCid, safePath, string } from './haps/validate'
import { payloadRepository, toCid } from './net/hashtree'

const MAX_MANIFEST = 8 * 1024 * 1024
export const MAX_ARCHIVE_BYTES = 512 * 1024 * 1024
const DOWNLOAD_CONCURRENCY = 4

export interface ManifestFile {
  path: string
  cid: string
  size: number
  executable: boolean
}

export interface DownloadProgress {
  doneFiles: number
  totalFiles: number
  doneBytes: number
  totalBytes: number
}

const manifestCache = new Map<string, Promise<ManifestFile[] | null>>()

async function fetchManifest(payload: string, manifestCid: string): Promise<ManifestFile[] | null> {
  const bytes = await payloadRepository(payload).readFile(toCid(manifestCid), { maxBytes: MAX_MANIFEST })
  if (!bytes) return null
  const record = object(JSON.parse(new TextDecoder().decode(bytes)), ['schema', 'files'], ['schema', 'files'], 'manifest')
  if (record.schema !== 'haps.files.v1' || !Array.isArray(record.files)) return null
  const files: ManifestFile[] = []
  const seen = new Set<string>()
  for (const entry of record.files) {
    const file = object(entry, ['path', 'cid', 'size', 'executable'], ['path', 'cid', 'size', 'executable'], 'file')
    const path = string(file.path, 'path')
    safePath(path)
    if (seen.has(path)) return null
    seen.add(path)
    const cid = string(file.cid, 'cid')
    parseCid(cid)
    if (typeof file.size !== 'number' || !Number.isSafeInteger(file.size) || file.size < 0) return null
    if (typeof file.executable !== 'boolean') return null
    files.push({ path, cid, size: file.size, executable: file.executable })
  }
  return files
}

/** Read and cache all verified file entries from a signed `haps.files.v1` manifest. */
export function loadReleaseManifest(payload: string, manifestCid: string): Promise<ManifestFile[] | null> {
  const key = `${payload}:${manifestCid}`
  let promise = manifestCache.get(key)
  if (!promise) {
    promise = fetchManifest(payload, manifestCid)
    manifestCache.set(key, promise)
    promise.then(
      (value) => {
        if (!value) manifestCache.delete(key)
      },
      () => manifestCache.delete(key),
    )
  }
  return promise
}

export function totalManifestBytes(files: readonly ManifestFile[]): number {
  let sum = 0
  for (const file of files) sum += file.size
  return sum
}

/** Read one verified file from a Haps payload repository. */
export async function readVerifiedFile(payload: string, file: ManifestFile, signal?: AbortSignal): Promise<Uint8Array> {
  if (signal?.aborted) throw new DOMException('Download cancelled', 'AbortError')
  const bytes = await payloadRepository(payload, signal).readFile(toCid(file.cid), { maxBytes: file.size })
  if (signal?.aborted) throw new DOMException('Download cancelled', 'AbortError')
  if (!bytes || bytes.byteLength !== file.size) {
    throw new Error(`Could not verify ${file.path} (${bytes ? `${bytes.byteLength} of ${file.size} bytes` : 'missing'})`)
  }
  return bytes
}

const encoder = new TextEncoder()
const ZERO_BLOCK = new Uint8Array(512)

function writeAscii(buf: Uint8Array, offset: number, text: string, maxLen: number) {
  const bytes = encoder.encode(text)
  buf.set(bytes.subarray(0, maxLen), offset)
}

function writeOctal(buf: Uint8Array, offset: number, value: number, width: number) {
  const octal = Math.max(0, Math.floor(value)).toString(8).padStart(width - 1, '0')
  writeAscii(buf, offset, octal.slice(-(width - 1)), width - 1)
  buf[offset + width - 1] = 0
}

function tarHeader(name: string, size: number, mode: number, mtimeSec: number, typeflag: number): Uint8Array {
  const header = new Uint8Array(512)
  writeAscii(header, 0, name, 100)
  writeOctal(header, 100, mode, 8)
  writeOctal(header, 108, 0, 8)
  writeOctal(header, 116, 0, 8)
  writeOctal(header, 124, size, 12)
  writeOctal(header, 136, mtimeSec, 12)
  header.fill(0x20, 148, 156) // Checksum field treated as spaces while computing.
  header[156] = typeflag
  writeAscii(header, 257, 'ustar', 6)
  writeAscii(header, 263, '00', 2)
  let checksum = 0
  for (let i = 0; i < 512; i++) checksum += header[i]
  const chk = checksum.toString(8).padStart(6, '0')
  writeAscii(header, 148, chk, 6)
  header[154] = 0
  header[155] = 0x20
  return header
}

function paxPathRecord(path: string): Uint8Array {
  const payload = ` path=${path}\n`
  let len = encoder.encode(payload).byteLength + 2
  while (true) {
    const line = `${len}${payload}`
    const bytes = encoder.encode(line)
    if (bytes.byteLength === len) return bytes
    len = bytes.byteLength
  }
}

/**
 * Build a standards-compliant POSIX USTAR/PAX `.tar` archive preserving Unix
 * executable modes (`0755`/`0644`) and arbitrarily long paths (macOS `.app` bundles).
 */
export function buildTar(
  entries: readonly { path: string; data: Uint8Array; executable: boolean }[],
  mtimeSec = Math.floor(Date.now() / 1000),
): Blob {
  const parts: BlobPart[] = []
  for (let i = 0; i < entries.length; i++) {
    const entry = entries[i]
    const cleanPath = entry.path.replace(/^\/+/, '')
    const pathBytes = encoder.encode(cleanPath)
    if (pathBytes.byteLength > 100) {
      const pax = paxPathRecord(cleanPath)
      parts.push(tarHeader(`PaxHeaders/${i}`, pax.byteLength, 0o644, mtimeSec, 0x78) as BlobPart)
      parts.push(pax as BlobPart)
      const paxPad = (512 - (pax.byteLength % 512)) % 512
      if (paxPad) parts.push(ZERO_BLOCK.subarray(0, paxPad) as BlobPart)
    }
    const mode = entry.executable ? 0o755 : 0o644
    parts.push(tarHeader(cleanPath, entry.data.byteLength, mode, mtimeSec, 0x30) as BlobPart)
    if (entry.data.byteLength > 0) {
      parts.push(entry.data as BlobPart)
      const pad = (512 - (entry.data.byteLength % 512)) % 512
      if (pad) parts.push(ZERO_BLOCK.subarray(0, pad) as BlobPart)
    }
  }
  parts.push(ZERO_BLOCK as BlobPart, ZERO_BLOCK as BlobPart)
  return new Blob(parts, { type: 'application/x-tar' })
}

function triggerBrowserDownload(blob: Blob, filename: string) {
  const url = URL.createObjectURL(blob)
  const link = document.createElement('a')
  link.href = url
  link.download = filename
  link.rel = 'noopener'
  document.body.appendChild(link)
  link.click()
  link.remove()
  setTimeout(() => URL.revokeObjectURL(url), 60_000)
}

export function fileBasename(path: string): string {
  const parts = path.split('/').filter(Boolean)
  return parts[parts.length - 1] || 'file'
}

/** Save the publisher's original file, verifying and reporting its chunks as they arrive. */
export async function downloadSingleFile(
  payload: string, file: ManifestFile, signal?: AbortSignal,
  options: { type?: string; onProgress?: (progress: DownloadProgress) => void } = {},
): Promise<void> {
  signal?.throwIfAborted()
  const parts: Blob[] = []
  let received = 0
  const report = (doneFiles: number) => options.onProgress?.({ doneFiles, totalFiles: 1, doneBytes: received, totalBytes: file.size })
  report(0)
  const read = new AbortController()
  const cancel = () => read.abort()
  signal?.addEventListener('abort', cancel, { once: true })
  try {
    signal?.throwIfAborted()
    const repository = payloadRepository(payload, read.signal)
    if (file.size === 0) {
      // A missing root and an empty file both produce an empty stream.
      if (!await repository.readFile(toCid(file.cid), { maxBytes: 0 })) throw new Error('File is unavailable.')
    } else {
      const stream = repository.readFileStream(toCid(file.cid), { prefetch: 4 })
      for await (const chunk of stream) {
        signal?.throwIfAborted()
        received += chunk.byteLength
        if (received > file.size) throw new Error('File exceeds its published size.')
        parts.push(new Blob([chunk as BlobPart]))
        report(0)
        signal?.throwIfAborted()
      }
      if (received !== file.size) throw new Error('File is incomplete.')
    }
    report(1)
    signal?.throwIfAborted()
    triggerBrowserDownload(new Blob(parts, { type: options.type ?? 'application/octet-stream' }), fileBasename(file.path))
  } catch (error) {
    signal?.throwIfAborted()
    throw error
  } finally {
    cancel()
    signal?.removeEventListener('abort', cancel)
  }
}

/**
 * Download and verify all files in a Haps release. Single-file releases save directly
 * under their own filename. Bundles default to POSIX tar to preserve executable
 * modes.
 */
export async function downloadReleaseFiles(
  payload: string,
  files: readonly ManifestFile[],
  options: {
    rootDir: string
    archiveName: string
    mtimeSec?: number
    signal?: AbortSignal
    onProgress?: (progress: DownloadProgress) => void
  },
): Promise<void> {
  if (!files.length) throw new Error('Release manifest contains no files')
  const totalBytes = totalManifestBytes(files)
  if (totalBytes > MAX_ARCHIVE_BYTES) {
    throw new Error('Release is too large for browser download; use haps install instead.')
  }
  if (files.length === 1) {
    await downloadSingleFile(payload, files[0], options.signal, { onProgress: options.onProgress })
    return
  }

  const results = new Array<{ path: string; data: Uint8Array; executable: boolean }>(files.length)
  let failed = false
  let nextIndex = 0
  let doneFiles = 0
  let doneBytes = 0
  options.onProgress?.({ doneFiles: 0, totalFiles: files.length, doneBytes: 0, totalBytes })

  const worker = async () => {
    while (!failed) {
      const idx = nextIndex++
      if (idx >= files.length) return
      const file = files[idx]
      let data: Uint8Array
      try {
        data = await readVerifiedFile(payload, file, options.signal)
      } catch (error) {
        failed = true
        throw error
      }
      if (failed) return
      results[idx] = { path: `${options.rootDir}/${file.path}`, data, executable: file.executable }
      doneFiles++
      doneBytes += data.byteLength
      options.onProgress?.({ doneFiles, totalFiles: files.length, doneBytes, totalBytes })
    }
  }

  await Promise.all(Array.from({ length: Math.min(DOWNLOAD_CONCURRENCY, files.length) }, worker))
  if (options.signal?.aborted) throw new DOMException('Download cancelled', 'AbortError')
  const archive = buildTar(results, options.mtimeSec)
  triggerBrowserDownload(archive, options.archiveName)
}
