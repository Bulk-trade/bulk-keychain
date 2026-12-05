const {test} = require('node:test');
const assert = require('node:assert/strict');
const {NativeKeypair, NativeSigner, prepareOrder, finalizePreparedTransaction} = require('../index.js');
const key = new NativeKeypair(Buffer.alloc(32, 1));
const signer = new NativeSigner(key, 'devnet');
const prepared = prepareOrder({type:'order',symbol:'BTC-USD',isBuy:true,price:100,size:1,orderType:{type:'limit',tif:'GTC'}},
  {signatureDomain:'devnet',account:key.pubkey,nonce:'42'});
const signature = signer.signBytes(prepared.messageBytes);
test('finalization verifies signature and prepared metadata', () => {
  assert.equal(finalizePreparedTransaction(prepared, signature).signature, signature);
  assert.equal(signer.signPrepared(prepared).signature, signature);
  for (const signature of ['bad', '1'.repeat(64)]) assert.throws(() => finalizePreparedTransaction(prepared, signature));
  const other = new NativeKeypair(Buffer.alloc(32, 2)).pubkey;
  for (const changes of [{account:other}, {signer:other}, {nonce:'43'}, {actions:'invalid-json'}, {messageBytes:Buffer.alloc(0)}]) {
    assert.throws(() => finalizePreparedTransaction({...prepared,...changes}, signature));
  }
});

test('signPrepared enforces the signer network domain', () => {
  const mainnet = prepareOrder({type:'order',symbol:'BTC-USD',isBuy:true,price:100,size:1,orderType:{type:'limit',tif:'GTC'}},
    {signatureDomain:'mainnet',account:key.pubkey,nonce:'42'});
  assert.throws(() => signer.signPrepared(mainnet), /network domain/);
  assert.equal(new NativeSigner(key, 'mainnet').signPrepared(mainnet).nonce, '42');
  assert.equal(finalizePreparedTransaction(mainnet, signer.signBytes(mainnet.messageBytes)).nonce, '42');
});

test('outputs omit version and finalization rejects the old explicit header', () => {
  assert.equal('version' in prepared, false);
  assert.equal('version' in signer.signPrepared(prepared), false);
  assert.equal('version' in finalizePreparedTransaction(prepared, signature), false);
  const explicitVersion = Buffer.alloc(4);
  explicitVersion.writeUInt32LE(12);
  const oldBytes = Buffer.concat([explicitVersion, prepared.messageBytes]);
  const oldPrepared = {...prepared, messageBytes:oldBytes};
  assert.throws(() => signer.signPrepared(oldPrepared), /canonical SDK signing bytes/);
  assert.throws(() => finalizePreparedTransaction(oldPrepared, signer.signBytes(oldBytes)), /canonical SDK signing bytes/);
});

test('oracle volume appears in the signed action', () => {
  const price = {timestamp:3, asset:'BTC-USD', price:100};
  const legacy = signer.signOraclePrices([price], '42');
  const framed = signer.signOraclePrices([{...price, buyVolume:1.25, sellVolume:2.5}], '42');
  assert.equal('bv' in JSON.parse(legacy.actions)[0].px, false);
  assert.deepEqual(JSON.parse(framed.actions)[0].px, {t:3, c:'BTC-USD', px:100, bv:1.25, sv:2.5});
  assert.notEqual(legacy.signature, framed.signature);
});

test('signing and finalization reject actions that differ from prepared bytes', () => {
  const actions = JSON.parse(prepared.actions);
  actions[0].l.px = 101;
  const changed = {...prepared, actions:JSON.stringify(actions)};
  const error = /prepared actions do not match canonical SDK signing bytes/;
  assert.throws(() => signer.signPrepared(changed), error);
  assert.throws(() => finalizePreparedTransaction(changed, signature), error);
});

test('direct signing preserves onFill and matches the prepared signature', () => {
  const order = {
    type: 'order', symbol: 'BTC-USD', isBuy: true, price: 100, size: 1,
    orderType: {type: 'limit', tif: 'GTC'},
    onFill: {
      actions: [{type: 'stop', symbol: 'BTC-USD', isBuy: false, size: 1, triggerPrice: 90, slippage: 25}],
    },
  };
  const nonce = '9007199254740993';
  const opts = {signatureDomain: 'devnet', account: key.pubkey, nonce};
  const prepared = prepareOrder(order, opts);
  const signed = signer.sign(order, nonce);

  const [action] = JSON.parse(signed.actions);
  assert.equal(action.of.trigger.l.px, 100);
  assert.equal(action.of.actions[0].st.slippage, 25);
  assert.deepEqual(signed, signer.signPrepared(prepared));
  assert.deepEqual(signer.signAll([order], nonce), [signed]);
  assert.deepEqual(signer.signGroup([order], nonce), signed);
});

test('sign and prepare reject invalid onFill inputs', () => {
  const order = {type: 'order', symbol: 'BTC-USD', isBuy: true, price: 100, size: 1};
  const opts = {signatureDomain: 'devnet', account: key.pubkey, nonce: '42'};
  const consequent = {type: 'cancelAll', symbols: ['BTC-USD']};
  const invalid = [
    [{...order, onFill: {actions: []}}, /at least one/],
    [{...consequent, onFill: {actions: [consequent]}}, /trigger must be a market or limit/],
    [{...order, onFill: {actions: [{...order, onFill: {actions: [consequent]}}]}}, /nested onFill/],
  ];
  for (const [input, error] of invalid) {
    assert.throws(() => signer.sign(input, opts.nonce), error);
    assert.throws(() => prepareOrder(input, opts), error);
  }
});
