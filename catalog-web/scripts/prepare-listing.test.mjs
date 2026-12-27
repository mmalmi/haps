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

for (const channel of ['haps','zapstore']) test(channel+' metadata round trip preserves identity and release references', async () => {
  const {source,previous} = input(channel)
  const draft = await prepareListing(source,previous,previous.id,'.',20)
  assert.equal(draft.kind,32267)
  assert.equal(draft.pubkey,previous.pubkey)
  assert.deepEqual(draft.tags.filter(t=>['vendor','f','d','haps_head','t'].includes(t[0])),previous.tags.filter(t=>t[0]!=='name'))
  assert.equal(draft.content,channel==='haps'?previous.content:source.description)
  if(channel==='haps') assert.equal(nativeListingMetadata(draft.tags).description,source.description)
  const replacement=finalizeEvent(draft,secret)
  assert.equal(await prepareListing(source,replacement,replacement.id,'.',25),null)
  for(const change of [{publisher:'e'.repeat(64)},{id:'other'},{release:'0.1.54'},{channel:channel==='haps'?'zapstore':'haps'}])
    await assert.rejects(()=>prepareListing({...source,...change},previous,previous.id,'.',20))
  await assert.rejects(()=>prepareListing(source,previous,'0'.repeat(64),'.',20))
  await assert.rejects(()=>prepareListing(source,{...previous,content:'changed'},previous.id,'.',20))
  await assert.rejects(()=>prepareListing(source,previous,previous.id,'.',9))
  const release=finalizeEvent({...draft,kind:channel==='haps'?30078:30063},secret)
  await assert.rejects(()=>prepareListing(source,release,release.id,'.',30))
})

for (const channel of ['haps','zapstore']) test(channel+' repository tag can be added alone, replaced and cleared', async () => {
  const {source,previous} = input(channel)
  const {name,summary,description,...coordinate} = source
  const repository = 'htree://npub1'+'q'.repeat(58)+'/app'
  const draft = await prepareListing({...coordinate,repository},previous,previous.id,'.',20)
  assert.deepEqual(draft.tags,[...previous.tags,['repository',repository]])
  assert.equal(draft.content,previous.content)
  const signed = finalizeEvent(draft,secret)
  assert.equal(await prepareListing({...coordinate,repository},signed,signed.id,'.',22),null)
  const moved = await prepareListing({...coordinate,repository:'https://example.com/app.git'},signed,signed.id,'.',22)
  assert.deepEqual(moved.tags,[...previous.tags,['repository','https://example.com/app.git']])
  assert.deepEqual((await prepareListing({...coordinate,repository:null},signed,signed.id,'.',22)).tags,previous.tags)
  for (const bad of ['', 'htree://self/app', repository+'#k=secret', repository+'/../x', 'http://example.com/app', 'https://user@example.com/app', 'javascript:alert(1)'])
    await assert.rejects(prepareListing({...coordinate,repository:bad},previous,previous.id,'.',20), /public/)
})

test('verified media is optional, ordered and content-addressed', async () => {
  const dir=mkdtempSync(join(tmpdir(),'haps-listing-test-'))
  try {
    const bytes=Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+ip1sAAAAASUVORK5CYII=','base64')
    writeFileSync(join(dir,'image.png'),bytes)
    const hash=createHash('sha256').update(bytes).digest('hex')
    const asset={file:'image.png',url:'https://cdn.zapstore.dev/'+hash+'.png'}
    const iris={...asset,url:'https://cdn.iris.to/'+hash+'.png'}
    for (const channel of ['haps','zapstore']) {
      const {source,previous} = input(channel)
      const {name,summary,description,...coordinate} = source
      await assert.rejects(() => prepareListing(coordinate,previous,previous.id,dir,20), /at least one/)
      const icon = channel === 'haps' ? iris : asset
      const draft = await prepareListing({...coordinate,icon},previous,previous.id,dir,20)
      assert.deepEqual(draft.tags,[...previous.tags,['icon',icon.url]])
      assert.equal(draft.content,previous.content)
      const signed = finalizeEvent(draft,secret)
      assert.equal(await prepareListing({...coordinate,icon},signed,signed.id,dir,22),null)
      const gallery = await prepareListing({...coordinate,images:[iris]},signed,signed.id,dir,22)
      assert.deepEqual(gallery.tags,[...signed.tags,['image',iris.url]])
      assert.equal(gallery.content,signed.content)
    }
    for (const channel of ['haps','zapstore']) {
      const {source,previous}=input(channel)
      const file = {file:'image.png'}
      const draft = await prepareListing({...source,icon:file,images:[file]},previous,previous.id,dir,20)
      const url = 'htree://nhash1qqsyf9e9lzwa60evkuewc8rxygfcquv7uq2ye4ezdg8mpaq7wxff24q9yyq4u0fc9k6dmq74n2jhgfun444hjq6qn6r9eqauh32gx5zf7ppmc9gufux7q'
      assert.deepEqual(draft.tags.slice(-2), [['icon',url],['image',url]])
      assert.equal(nativeListingMetadata(draft.tags).icon, url.replace('htree://','https://appstore.iris.to/artwork/'))
      const signed = finalizeEvent(draft,secret)
      assert.equal(await prepareListing({...source,icon:{...file,url}},signed,signed.id,dir,22),null)
      await assert.rejects(prepareListing({...source,images:[file,file]},previous,previous.id,dir,20), /Duplicate/)
      await assert.rejects(prepareListing({...source,images:Array(17).fill(file)},previous,previous.id,dir,20), /up to 16/)
      writeFileSync(join(dir,'other.png'), Buffer.concat([bytes, Buffer.from([1])]))
      await assert.rejects(prepareListing({...source,icon:{file:'other.png',url}},previous,previous.id,dir,20), /CHK differs/)
    }
    const {source,previous}=input('zapstore')
    assert.ok(await prepareListing({...source,icon:iris},previous,previous.id,dir,20))
    await assert.rejects(()=>prepareListing({...source,icon:{...iris,url:iris.url.replace('/cdn.','/upload.')}},previous,previous.id,dir,20))
    for (const url of [iris.url.replace('/cdn.', '/upload.'), iris.url+'?track=1', iris.url.slice(0,-4), iris.url+'\n']) {
      await assert.rejects(()=>prepareListing({...source,images:[{...iris,url}]},previous,previous.id,dir,20))
    }
    const updated=finalizeEvent(await prepareListing({...source,icon:asset,images:[asset]},previous,previous.id,dir,20),secret)
    assert.equal(await prepareListing(source,updated,updated.id,dir,22),null)
    const clear=await prepareListing({...source,icon:null,images:[]},updated,updated.id,dir,22)
    assert.equal(clear.tags.some(t=>t[0]==='icon'||t[0]==='image'),false)
    for(const url of ['https://cdn.zapstore.dev/'+'0'.repeat(64),asset.url+'?id=1',asset.url.replace('cdn.zapstore.dev','other.test')])
      await assert.rejects(()=>prepareListing({...source,icon:{...asset,url}},previous,previous.id,dir,20))
  } finally { rmSync(dir,{recursive:true}) }
})
