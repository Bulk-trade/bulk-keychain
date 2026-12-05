// Build with wasm-pack --target nodejs, then set BULK_KEYCHAIN_WASM_MODULE to the generated .js.
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const w = require(process.env.BULK_KEYCHAIN_WASM_MODULE || '../pkg/bulk_keychain_wasm.js');
const key = new w.WasmKeypair(new Uint8Array(32).fill(1));
const signer = new w.WasmSigner(key, 'devnet');
const nonce = '9007199254740993';
const order = {type:'order',symbol:'BTC-USD',isBuy:true,price:100,size:1,orderType:{type:'limit',tif:'GTC'}};
const market = {...order, orderType:{type:'market',isMarket:true,triggerPx:0},slippage:100};
const fixtures = [];
function roundtrip(name, transaction) {
  const parsed = JSON.parse(JSON.stringify(transaction));
  assert.deepEqual(parsed.actions, transaction.actions);
  assert.equal('version' in parsed, false);
  assert.equal(parsed.nonce, nonce);
  assert.equal(typeof parsed.nonce, 'string');
  assert.equal(Object.getPrototypeOf(parsed.actions[0]), Object.prototype);
  assert.ok(Object.keys(parsed.actions[0]).length > 0);
  fixtures.push({name, transaction:parsed});
  return parsed;
}
test('oracle volume selects schema 6 through typed and compact inputs', () => {
  const opts = {signatureDomain:'devnet',account:key.pubkey,nonce};
  const price = {timestamp:3n,asset:'BTC-USD',price:100};
  const legacy = signer.signOraclePrices([price], nonce);
  const framed = signer.signOraclePrices([{...price,buyVolume:1.25,sellVolume:2.5}], nonce);
  const prepared = w.prepareActionGroup([{px:{t:3,c:'BTC-USD',px:100,bv:1.25,sv:2.5}}], opts);
  assert.equal('bv' in legacy.actions[0].px, false);
  assert.deepEqual(framed.actions, prepared.actions);
  assert.equal(signer.signPrepared(prepared).signature, framed.signature);

  const zeroVolume = signer.signOraclePrices([{...price,buyVolume:-0,sellVolume:2.5}], nonce);
  const compactZero = w.prepareActionGroup([{px:{t:3,c:'BTC-USD',px:100,bv:-0,sv:2.5}}], opts);
  assert.equal(signer.signPrepared(compactZero).signature, zeroVolume.signature);
  assert.deepEqual(JSON.parse(JSON.stringify(zeroVolume)).actions, zeroVolume.actions);
});
test('signed, grouped and finalized actions serialize as JSON objects', () => {
  assert.equal(roundtrip('limit', signer.sign(order, nonce)).actions[0].l.c, 'BTC-USD');
  roundtrip('group', signer.signGroup([order, market], nonce));
  for (const [i, tx] of signer.signAll([order], nonce).entries()) roundtrip('all-' + i, tx);
  const onFill = {...order,onFill:{actions:[market]}};
  const prepared = w.prepareOrder(onFill, {signatureDomain:'devnet',account:key.pubkey,nonce});
  assert.deepEqual(JSON.parse(JSON.stringify(prepared.actions)), prepared.actions);
  assert.equal(prepared.actions[0].of.actions[0].m.slippage, 100);
  const signature = signer.signBytes(prepared.messageBytes);
  roundtrip('finalized-onfill', prepared.finalize(signature));
  roundtrip('sign-prepared', signer.signPrepared(prepared));
  roundtrip('multisig', signer.signMultisigPropose(key.pubkey, [{l:{c:'BTC-USD',b:true,px:100,sz:1,tif:'GTC',r:false,i:false}}], nonce));
  if (process.env.BULK_KEYCHAIN_JSON_FIXTURES) fs.writeFileSync(process.env.BULK_KEYCHAIN_JSON_FIXTURES, JSON.stringify(fixtures, null, 2));
});

test('inline onFill survives direct signing and batch preparation', () => {
  const stop = {type:'stop',symbol:'BTC-USD',isBuy:false,size:1,triggerPrice:90,slippage:25};
  const onFill = {...order,onFill:{actions:[stop]}};
  const options = {signatureDomain:'devnet',account:key.pubkey,nonce};
  const expected = signer.signPrepared(w.prepareOrder(onFill, options));
  assert.equal(expected.actions[0].of.trigger.l.px, 100);
  assert.equal(expected.actions[0].of.actions[0].st.slippage, 25);

  assert.deepEqual(signer.sign(onFill, nonce), expected);
  assert.deepEqual(signer.signAll([onFill], nonce), [expected]);
  assert.deepEqual(signer.signGroup([onFill], nonce), expected);
  assert.deepEqual(signer.signPrepared(w.prepareAll([onFill], options)[0]), expected);
  assert.deepEqual(signer.signPrepared(w.prepareGroup([onFill], options)), expected);

  assert.throws(() => signer.sign({...order,onFill:{actions:[]}}, nonce), /at least one/);
  assert.throws(() => signer.sign({...order,onFill:{actions:[onFill]}}, nonce), /nested onFill/);
  assert.throws(() => signer.sign({...stop,onFill:onFill.onFill}, nonce), /market or limit/);
});

test('automatic nonce ranges stay disjoint within one clock tick', () => {
  const options = {signatureDomain:'devnet',account:key.pubkey};
  const highFrequency = w.WasmSigner.withNonceManager(key, 'highFrequency', 'devnet');
  const dateNow = Date.now;
  const tick = dateNow();
  Date.now = () => tick;
  try {
    const transactions = [
      ...w.prepareAll([order, market], options),
      w.prepareOrder(order, options),
      ...signer.signAll([order, market]),
      signer.sign(order),
      ...highFrequency.signOrdersBatch([[order], [market]]),
      highFrequency.sign(order),
      ...w.WasmSigner.withNonceManager(key, 'counter', 'devnet').signAll([order, market]),
    ];
    const start = BigInt(transactions[0].nonce);
    assert.deepEqual(
      transactions.map(tx => BigInt(tx.nonce)),
      transactions.map((_, index) => start + BigInt(index)),
    );
  } finally {
    Date.now = dateNow;
  }
});

test('explicit batch nonces are checked without advancing the counter', () => {
  const counter = w.WasmSigner.withNonceManager(key, 'counter', 'devnet');
  const options = {signatureDomain:'devnet',account:key.pubkey,nonce:'18446744073709551615'};
  assert.equal(counter.sign(order).nonce, '0');
  assert.throws(() => counter.signAll([order, market], options.nonce), /nonce range exceeds u64/);
  assert.throws(() => w.prepareAll([order, market], options), /nonce range exceeds u64/);
  assert.equal(counter.signAll([order], options.nonce)[0].nonce, options.nonce);
  assert.equal(counter.sign(order).nonce, '1');
});

test('compact orders preserve builder codes and decimal strings through signing', () => {
  const options = {signatureDomain:'devnet',account:key.pubkey,nonce};
  const builderCode = {to:key.pubkey,fee:4};
  const actions = [
    {l:{c:'BTC-USD',b:true,px:'100.25',sz:'1.25',tif:'GTC',r:false,i:false,builderCode}},
    {m:{c:'BTC-USD',b:true,sz:'1.25',r:false,i:false,slippage:'25.5',builderCode}},
    {st:{c:'BTC-USD',d:false,sz:'1.25',tr:'90.5',lim:'88.75',i:false}},
    {tp:{c:'BTC-USD',d:true,sz:'1.25',tr:'110.5',lim:'108.75',i:false}},
    {rng:{c:'BTC-USD',d:false,sz:'1.25',pmin:'90.5',pmax:'110.5',lmin:'88.75',lmax:'108.75',i:false}},
    {trl:{c:'BTC-USD',b:true,sz:'1.25',trb:100,stb:10,lim:'88.75',i:false}},
  ];
  const signed = signer.signPrepared(w.prepareActionGroup(actions, options));
  assert.deepEqual(signed.actions, [
    {l:{...actions[0].l,px:100.25,sz:1.25}},
    {m:{...actions[1].m,sz:1.25,slippage:25.5}},
    {st:{...actions[2].st,sz:1.25,tr:90.5,lim:88.75}},
    {tp:{...actions[3].tp,sz:1.25,tr:110.5,lim:108.75}},
    {rng:{...actions[4].rng,sz:1.25,pmin:90.5,pmax:110.5,lmin:88.75,lmax:108.75}},
    {trl:{...actions[5].trl,sz:1.25,lim:88.75}},
  ]);
  const proposal = signer.signPrepared(w.prepareMultisigPropose(key.pubkey, actions, options));
  assert.deepEqual(proposal.actions[0].msp.a, signed.actions);
});

test('post-only slide and join match across friendly and compact orders', () => {
  const options = {signatureDomain:'devnet',account:key.pubkey,nonce};
  const orderIds = new Set();
  for (const tif of ['ALO_SLIDE', 'ALO_JOIN']) {
    const input = {...order,orderType:{type:'limit',tif:tif.toLowerCase()}};
    const signed = signer.sign(input, nonce);
    const prepared = w.prepareOrder(input, options);
    assert.equal(signed.actions[0].l.tif, tif);
    assert.deepEqual(signed, signer.signPrepared(prepared));

    const compact = w.prepareActionGroup(signed.actions, options);
    assert.deepEqual(compact.messageBytes, prepared.messageBytes);
    assert.ok(w.prepareWalletMessage(prepared, 'offchain').clearSignMessage.includes(`tif=${tif} `));
    assert.ok(prepared.orderId);
    orderIds.add(prepared.orderId);
  }
  assert.equal(orderIds.size, 2);
});

test('compact conditional limits distinguish omitted values from invalid decimals', () => {
  const options = {signatureDomain:'devnet',account:key.pubkey,nonce};
  const stop = {c:'BTC-USD',d:false,sz:1,tr:90};
  const omitted = w.prepareActionGroup([{st:stop}], options);
  const explicitNull = w.prepareActionGroup([{st:{...stop,lim:null}}], options);
  assert.deepEqual(explicitNull.messageBytes, omitted.messageBytes);
  for (const lim of ['invalid', 'NaN', '0', '0.000000001', '1e100', false]) {
    assert.throws(
      () => w.prepareActionGroup([{st:{...stop,lim}}], options),
      /lim must be a positive decimal/,
    );
  }
});

test('multisig proposal lifetime survives signing and preparation', () => {
  const multisig = key.pubkey;
  const options = {signatureDomain:'devnet',account:key.pubkey,nonce};
  const actions = [{cxa:{c:['BTC-USD']}}];
  const lifetime = 3600;
  const compact = w.prepareActionGroup([{msp:{m:multisig,a:actions,l:lifetime}}], options);
  const named = w.prepareMultisigPropose(multisig, actions, {...options,proposalLifetimeSecs:lifetime});
  const signed = signer.signMultisigPropose(multisig, actions, nonce, lifetime);
  assert.equal(signed.actions[0].msp.l, lifetime);
  assert.deepEqual(compact.messageBytes, named.messageBytes);
  assert.deepEqual(signer.signPrepared(named), signed);
  assert.equal(signer.signMultisigPropose(multisig, actions, nonce).actions[0].msp.l, undefined);
  assert.throws(() => signer.signMultisigPropose(multisig, actions, nonce, 3600.5), /integer/);
  assert.throws(() => w.prepareActionGroup([{msp:{m:multisig,a:actions,l:3600.5}}], options), /proposal lifetime/);
});

test('multisig policy updates preserve omitted fields and explicit zero', () => {
  const multisig = key.pubkey;
  const options = {signatureDomain:'devnet',account:key.pubkey,nonce};
  const update = {m:multisig,signers:[key.pubkey],threshold:1};
  const partial = w.prepareActionGroup([{msu:update}], options);
  const named = w.prepareUpdateMultisigPolicy(multisig, update.signers, update.threshold, options);
  assert.deepEqual(partial.actions, [{msu:update}]);
  assert.deepEqual(partial.messageBytes, named.messageBytes);
  assert.deepEqual(signer.signUpdateMultisigPolicy(multisig, update.signers, update.threshold, undefined, undefined, nonce),
    signer.signPrepared(partial));

  const timing = {timeLockSecs:0,proposalLifetimeSecs:3600};
  const fullOptions = {...options,...timing};
  const full = w.prepareUpdateMultisigPolicy(multisig, update.signers, update.threshold, fullOptions);
  assert.deepEqual(full.actions, [{msu:{...update,...timing}}]);
  assert.notDeepEqual(full.messageBytes, partial.messageBytes);

  const timingOnly = {msu:{m:multisig,timeLockSecs:0}};
  const proposal = w.prepareMultisigPropose(multisig, [timingOnly], options);
  assert.deepEqual(proposal.actions[0].msp.a, [timingOnly]);
  assert.throws(() => w.prepareActionGroup([{msu:{...update,timeLockSecs:-1}}], options), /invalid multisig policy update/);
});

test('multisig proposal IDs must be non-negative safe integers', () => {
  const multisig = key.pubkey;
  const options = {signatureDomain:'devnet',account:key.pubkey,nonce};
  for (const [method, tag] of [['Approve','msa'], ['Reject','msr'], ['Cancel','msc'], ['Execute','mse']]) {
    for (const id of [0, 42, Number.MAX_SAFE_INTEGER]) {
      const prepared = w[`prepareMultisig${method}`](multisig, id, options);
      const signed = signer[`signMultisig${method}`](multisig, id, nonce);
      const compact = w.prepareActionGroup([{[tag]:{m:multisig,p:id}}], options);
      const named = w.prepareActionGroup([{[`multisig${method}`]:{multisig,proposalId:id}}], options);
      assert.deepEqual(signed.actions, [{[tag]:{m:multisig,p:id}}]);
      assert.deepEqual(signed, signer.signPrepared(prepared));
      assert.deepEqual(compact.messageBytes, prepared.messageBytes);
      assert.deepEqual(named.messageBytes, prepared.messageBytes);
    }
    for (const id of [-1, 1.9, NaN, Infinity, Number.MAX_SAFE_INTEGER + 1, '1', true, null, undefined]) {
      const error = /proposal ID must be a non-negative safe JavaScript integer/;
      assert.throws(() => w[`prepareMultisig${method}`](multisig, id, options), error);
      assert.throws(() => signer[`signMultisig${method}`](multisig, id, nonce), error);
      const compactError = typeof id === 'number' && !Number.isFinite(id) ? /action numbers must be finite/ : error;
      assert.throws(() => w.prepareActionGroup([{[tag]:{m:multisig,p:id}}], options), compactError);
    }
  }
});

test('non-finite JavaScript prices fail before compact or friendly signing', () => {
  const options = {signatureDomain:'devnet',account:key.pubkey,nonce};
  const compact = {c:'BTC-USD',d:false,sz:1,tr:90};
  const friendly = {type:'stop',symbol:'BTC-USD',isBuy:false,size:1,triggerPrice:90};
  for (const price of [NaN, Infinity, -Infinity]) {
    const onFill = {of:{trigger:{l:{c:'BTC-USD',b:true,px:100,sz:1,tif:'GTC'}},actions:[{st:{...compact,lim:price}}]}};
    assert.throws(() => w.prepareActionGroup([{st:{...compact,lim:price}}], options), /finite/);
    assert.throws(() => w.prepareMultisigPropose(key.pubkey, [onFill], options), /finite/);
    assert.throws(() => signer.sign({...friendly,limitPrice:price}, nonce), /finite/);
  }
  assert.deepEqual(
    w.prepareActionGroup([{st:{...compact,lim:null}}], options).messageBytes,
    w.prepareOrder(friendly, options).messageBytes,
  );
});

test('typed Solana instruction byte arrays and account objects stay unchanged', () => {
  const instruction = w.buildDepositInstruction(key.pubkey, '9007199254740993');
  assert.ok(Array.isArray(instruction.data));
  assert.equal(instruction.data.length, 9);
  assert.equal(typeof instruction.accounts[0].isSigner, 'boolean');
  assert.deepEqual(JSON.parse(JSON.stringify(instruction)), instruction);
});
