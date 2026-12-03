import assert from 'node:assert/strict';
import test from 'node:test';
import worker from './worker.mjs';

const legacy = 'https://haps.hashtree.cc';

test('legacy installer reads the current catalog response for GET and HEAD', async () => {
  for (const method of ['GET', 'HEAD']) {
    const request = new Request(legacy + '/install.sh?source=old', {
      method, headers: { 'If-None-Match': '"old"', Cookie: 'private=1' },
    });
    const env = { CATALOG: { fetch(url, init) {
      assert.equal(url, 'https://appstore.iris.to/install.sh');
      assert.equal(init.method, method);
      assert.deepEqual([...init.headers], [['if-none-match', '"old"']]);
      return new Response(method === 'GET' ? '#!/bin/sh\n' : null, { headers: { ETag: '"current"' } });
    } } };
    const response = await worker.fetch(request, env);
    assert.equal(response.status, 200);
    assert.equal(response.headers.get('etag'), '"current"');
    assert.equal(await response.text(), method === 'GET' ? '#!/bin/sh\n' : '');
  }
});

test('other paths redirect with their query and installer writes return 405', async () => {
  for (const origin of [legacy, 'https://haps.iris.to']) {
    const response = await worker.fetch(new Request(origin + '/install/?from=old'), {});
    assert.equal(response.status, 308);
    assert.equal(response.headers.get('location'), 'https://appstore.iris.to/install/?from=old');
  }
  const rejected = await worker.fetch(new Request(legacy + '/install.sh', { method: 'POST' }), {});
  assert.equal(rejected.status, 405);
});
