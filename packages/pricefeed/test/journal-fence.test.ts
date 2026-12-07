import assert from 'node:assert/strict';
import { test } from 'node:test';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { Journal } from '../src/journal.js';

test('SQLite raw evidence survives restart; duplicate writers are fenced and expired owners cannot append',()=>{
  const directory=mkdtempSync(join(tmpdir(),'pricefeed-journal-'));
  const path=join(directory,'journal.sqlite');
  let a:Journal|undefined,b:Journal|undefined;
  try{
    a=new Journal(path);b=new Journal(path);
    const fence=a.acquire('crypto','writer-a',1000n,1000n);
    assert.throws(()=>b!.acquire('crypto','writer-b',1001n,1000n),/WRITER_BUSY/);
    a.append('crypto','writer-a',fence,1002n,{body:'{"timestamp":"999"}',status:'DEGRADED'});
    a.close();a=undefined;
    const takeover=b.acquire('crypto','writer-b',2000n,1000n);
    assert.ok(takeover>fence);
    assert.throws(()=>b!.append('crypto','writer-a',fence,2001n,{body:'unsafe'}),/WRITER_FENCED/);
    const rows=b.read('crypto');assert.equal(rows.length,1);assert.equal(rows[0]!.payload.body,'{"timestamp":"999"}');
    assert.equal(b.verify(),true);
  }finally{a?.close();b?.close();rmSync(directory,{recursive:true,force:true});}
});
