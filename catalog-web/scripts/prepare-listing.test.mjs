import { test } from 'node:test'
import assert from 'node:assert/strict'
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { createHash } from 'node:crypto'
import { finalizeEvent, generateSecretKey } from 'nostr-tools/pure'
import { nativeListingMetadata } from '../src/lib/listing-metadata.ts'
import { prepareListing } from './prepare-listing.mjs'

const secret = generateSecretKey()
const pointer = { id: 'a'.repeat(64), version: '0.1.53', target: 'x86_64-unknown-linux-gnu' }
function input(channel) {
  const native = channel === 'haps'
  const id = native ? 'app' : 'org.example.app'
  const tags = [['d',id], ['name','App'], ...(native ? [['haps_head','1'],['t','haps']] : [['f','android-arm64-v8a']]), ['vendor','retained']]
  const previous = finalizeEvent({kind:32267,created_at:10,tags,content:native ? JSON.stringify({schema:'haps.package-head.v1', releases:[pointer]}) : 'Earlier copy'},secret)
  const source = {schema:'haps.listing.v1',channel,publisher:previous.pubkey,id,name:'App',summary:'Short text',description:'Longer description'}
  return {source,previous}
}

for (const channel of ['haps','zapstore']) test(channel+' metadata round trip preserves identity and release references', () => {
  const {source,previous} = input(channel)
  const draft = prepareListing(source,previous,previous.id,'.',20)
  assert.equal(draft.kind,32267)
  assert.equal(draft.pubkey,previous.pubkey)
  assert.deepEqual(draft.tags.filter(t=>['vendor','f','d','haps_head','t'].includes(t[0])),previous.tags.filter(t=>t[0]!=='name'))
  assert.equal(draft.content,channel==='haps'?previous.content:source.description)
  if(channel==='haps') assert.equal(nativeListingMetadata(draft.tags).description,source.description)
  const replacement=finalizeEvent(draft,secret)
  assert.equal(prepareListing(source,replacement,replacement.id,'.',25),null)
  for(const change of [{publisher:'e'.repeat(64)},{id:'other'},{release:'0.1.54'},{channel:channel==='haps'?'zapstore':'haps'}])
    assert.throws(()=>prepareListing({...source,...change},previous,previous.id,'.',20))
  assert.throws(()=>prepareListing(source,previous,'0'.repeat(64),'.',20))
  assert.throws(()=>prepareListing(source,{...previous,content:'changed'},previous.id,'.',20))
  assert.throws(()=>prepareListing(source,previous,previous.id,'.',9))
  const release=finalizeEvent({...draft,kind:channel==='haps'?30078:30063},secret)
  assert.throws(()=>prepareListing(source,release,release.id,'.',30))
})

test('verified media is optional, ordered and content-addressed', () => {
  const dir=mkdtempSync(join(tmpdir(),'haps-listing-test-'))
  try {
    const bytes=Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+a0uUAAAAASUVORK5CYII=','base64')
    writeFileSync(join(dir,'image.png'),bytes)
    const hash=createHash('sha256').update(bytes).digest('hex')
    const asset={file:'image.png',url:'https://cdn.zapstore.dev/'+hash+'.png'}
    const {source,previous}=input('zapstore')
    const updated=finalizeEvent(prepareListing({...source,icon:asset,images:[asset]},previous,previous.id,dir,20),secret)
    assert.equal(prepareListing(source,updated,updated.id,dir,22),null)
    const clear=prepareListing({...source,icon:null,images:[]},updated,updated.id,dir,22)
    assert.equal(clear.tags.some(t=>t[0]==='icon'||t[0]==='image'),false)
    for(const url of ['https://cdn.zapstore.dev/'+'0'.repeat(64),asset.url+'?id=1',asset.url.replace('cdn.zapstore.dev','other.test')])
      assert.throws(()=>prepareListing({...source,icon:{...asset,url}},previous,previous.id,dir,20))
  } finally { rmSync(dir,{recursive:true}) }
})
