import {
  address, createSolanaRpc, getAddressDecoder, getAddressEncoder, getBase64Encoder,
  getOptionDecoder, getProgramDerivedAddress, getStructDecoder, getU8Decoder,
  getU32Decoder, getU32Encoder, getU64Decoder, isSolanaError, unwrapOption,
  SOLANA_ERROR__JSON_RPC__SERVER_ERROR_BLOCK_CLEANED_UP, SOLANA_ERROR__JSON_RPC__SERVER_ERROR_BLOCK_NOT_AVAILABLE,
  SOLANA_ERROR__JSON_RPC__SERVER_ERROR_LONG_TERM_STORAGE_SLOT_SKIPPED, SOLANA_ERROR__JSON_RPC__SERVER_ERROR_SLOT_SKIPPED,
  type Address, type Decoder, type ReadonlyUint8Array,
} from '@solana/kit';
import { LOADER_V3_PROGRAM_ADDRESS } from '@solana-program/loader-v3';
import { getMintDecoder, getMintSize, getTokenDecoder, getTokenSize, TOKEN_PROGRAM_ADDRESS } from '@solana-program/token';
import { ADDRESS_LOOKUP_TABLE_PROGRAM_ADDRESS, getAddressLookupTableDecoder } from '@solana-program/address-lookup-table';
import * as engine from '../engine/index.js';
import * as oracle from '../oracle/index.js';
import * as venue from '../venue/index.js';
import * as native from '../native/index.js';
import { decodeEngineListing, ENGINE_ACCOUNT_LAYOUT } from '../layouts.js';
import { parseSolanaManifest, type ProgramName, type SolanaManifest } from './schema.js';
export { parseSolanaManifest, solanaManifestSchema, type SolanaManifest, type ProgramName } from './schema.js';

export type ManifestRpc = ReturnType<typeof createSolanaRpc>;
export type TrustedProgram = {
  address: Address;
  /** SHA-256 of the entire independently built ELF, including its trailing zeroes. */
  buildSha256: string;
  buildBytes: number;
  upgradeAuthority: Address | null;
};
/** Supplied by the reviewed deployment/build workflow, never by the candidate manifest. */
export type ManifestTrust = {
  cluster: SolanaManifest['cluster'];
  genesisHash: string;
  programs: Record<ProgramName, TrustedProgram>;
  altAddresses: readonly Address[];
};
export type GenerateManifestInput = {
  rpc: ManifestRpc;
  cluster: SolanaManifest['cluster'];
  trusted: ManifestTrust;
  marketIds: readonly Uint8Array[];
  altAddresses: readonly Address[];
};

const PROGRAMS = {
  engine: engine.EROS_ENGINE_PROGRAM_ADDRESS,
  oracle: oracle.EROS_ORACLE_PROGRAM_ADDRESS,
  venue: venue.EROS_VENUE_PROGRAM_ADDRESS,
  native: native.EROS_NATIVE_PROGRAM_ADDRESS,
} as const;
const names = Object.keys(PROGRAMS) as ProgramName[];
const utf8 = new TextEncoder();
const keyBytes = (key: Address) => getAddressEncoder().encode(key);
const hex = (bytes: ReadonlyUint8Array) => Array.from(bytes, x => x.toString(16).padStart(2, '0')).join('');
const equalBytes = (a: ReadonlyUint8Array, b: ReadonlyUint8Array) => a.length === b.length && a.every((x, i) => x === b[i]);
const json = (value: unknown) => JSON.stringify(value, (_, v: unknown) => typeof v === 'bigint' ? v.toString() : v);
const same = (a: unknown, b: unknown) => json(a) === json(b);
const requireEqual = (a: unknown, b: unknown, message: string) => { if (!same(a, b)) throw new Error(message); };
const sha256 = async (bytes: Uint8Array) => hex(new Uint8Array(await crypto.subtle.digest('SHA-256', new Uint8Array(bytes))));
const pda = async (programAddress: Address, ...seeds: (string | ReadonlyUint8Array)[]) =>
  (await getProgramDerivedAddress({ programAddress, seeds: seeds.map(s => typeof s === 'string' ? utf8.encode(s) : s) }))[0];

// The pinned loader-v3 JS client has no account decoders. These two structures
// mirror solana-loader-v3-interface::UpgradeableLoaderState (Bincode u32 enum,
// u64 slot, u8 Option tag). ProgramData reserves the full Option<Pubkey> width
// even when authority is None; never locate the ELF at the short None encoding.
const programDecoder = getStructDecoder([
  ['tag', getU32Decoder()], ['programData', getAddressDecoder()],
]);
const programDataDecoder = getStructDecoder([
  ['tag', getU32Decoder()], ['slot', getU64Decoder()],
  ['upgradeAuthority', getOptionDecoder(getAddressDecoder(), { prefix: getU8Decoder(), noneValue: 'zeroes' })],
]);

type Account = { owner: Address; executable: boolean; data: Uint8Array };
function reader(rpc: ManifestRpc, minContextSlot: bigint) {
  let latestContextSlot = minContextSlot;
  const read = async (key: Address, label: string, optional = false): Promise<Account | null> => {
    const response = await rpc.getAccountInfo(key, { encoding: 'base64', commitment: 'finalized', minContextSlot }).send();
    if (response.context.slot > latestContextSlot) latestContextSlot = response.context.slot;
    if (!response.value) {
      if (optional) return null;
      throw new Error(`MANIFEST_ACCOUNT_MISSING:${label}`);
    }
    return { owner: response.value.owner, executable: response.value.executable, data: new Uint8Array(getBase64Encoder().encode(response.value.data[0])) };
  };
  const owned = async (key: Address, owner: Address, label: string) => {
    const account = (await read(key, label))!;
    if (account.owner !== owner) throw new Error(`MANIFEST_ACCOUNT_OWNER_MISMATCH:${label}`);
    return account;
  };
  const anchor = async <T>(key: Address, owner: Address, label: string, decoder: Decoder<T>, discriminator: ReadonlyUint8Array) => {
    const account = await owned(key, owner, label);
    if (account.executable || !equalBytes(account.data.subarray(0, discriminator.length), discriminator)) {
      throw new Error(`MANIFEST_ACCOUNT_DISCRIMINATOR_MISMATCH:${label}`);
    }
    try { return decoder.decode(account.data); }
    catch { throw new Error(`MANIFEST_ACCOUNT_LAYOUT_MISMATCH:${label}`); }
  };
  const mint = async (key: Address, label: string) => {
    const account = await owned(key, TOKEN_PROGRAM_ADDRESS, label);
    if (account.executable || account.data.length !== getMintSize()) throw new Error(`MANIFEST_MINT_LAYOUT_MISMATCH:${label}`);
    const value = getMintDecoder().decode(account.data);
    if (!value.isInitialized) throw new Error(`MANIFEST_MINT_UNINITIALIZED:${label}`);
    return { address: key, decimals: value.decimals, mintAuthority: unwrapOption(value.mintAuthority), freezeAuthority: unwrapOption(value.freezeAuthority) };
  };
  const token = async (key: Address, mintAddress: Address, authority: Address, label: string) => {
    const account = await owned(key, TOKEN_PROGRAM_ADDRESS, label);
    if (account.executable || account.data.length !== getTokenSize()) throw new Error(`MANIFEST_TOKEN_LAYOUT_MISMATCH:${label}`);
    const value = getTokenDecoder().decode(account.data);
    if (value.mint !== mintAddress || value.owner !== authority || value.state !== 1
      || unwrapOption(value.delegate) !== null || unwrapOption(value.closeAuthority) !== null) {
      throw new Error(`MANIFEST_TOKEN_BINDING_MISMATCH:${label}`);
    }
  };
  const lookupTable = async (key: Address) => {
    const account = await owned(key, ADDRESS_LOOKUP_TABLE_PROGRAM_ADDRESS, 'addressLookupTable');
    const table = getAddressLookupTableDecoder().decode(account.data);
    if (account.executable || table.discriminator !== 1 || table.deactivationSlot !== 0xffff_ffff_ffff_ffffn) throw new Error('MANIFEST_ALT_INVALID');
    return { address: key, authority: unwrapOption(table.authority), addresses: table.addresses,
      deactivationSlot: table.deactivationSlot.toString(), lastExtendedSlot: table.lastExtendedSlot.toString() };
  };
  return { read, owned, anchor, mint, token, lookupTable, contextSlot: () => latestContextSlot };
}

async function readPrograms(read: ReturnType<typeof reader>, trust: ManifestTrust): Promise<SolanaManifest['programs']> {
  const result = {} as SolanaManifest['programs'];
  for (const name of names) {
    const pin = trust.programs[name];
    if (pin.address !== PROGRAMS[name]) throw new Error(`MANIFEST_PROGRAM_ID_MISMATCH:${name}`);
    if (!Number.isSafeInteger(pin.buildBytes) || pin.buildBytes <= 0 || !/^[0-9a-f]{64}$/.test(pin.buildSha256)) {
      throw new Error(`MANIFEST_BUILD_PIN_INVALID:${name}`);
    }
    const program = await read.owned(pin.address, LOADER_V3_PROGRAM_ADDRESS, name);
    if (!program.executable || program.data.length !== programDecoder.fixedSize) throw new Error(`MANIFEST_PROGRAM_LAYOUT_MISMATCH:${name}`);
    const state = programDecoder.decode(program.data);
    const expectedData = await pda(LOADER_V3_PROGRAM_ADDRESS, keyBytes(pin.address));
    if (state.tag !== 2 || state.programData !== expectedData) throw new Error(`MANIFEST_PROGRAM_DATA_MISMATCH:${name}`);
    const data = await read.owned(expectedData, LOADER_V3_PROGRAM_ADDRESS, `${name}:ProgramData`);
    if (data.executable || data.data.length < programDataDecoder.fixedSize) throw new Error(`MANIFEST_PROGRAM_DATA_MISMATCH:${name}`);
    const metadata = programDataDecoder.decode(data.data);
    if (metadata.tag !== 3) throw new Error(`MANIFEST_PROGRAM_DATA_MISMATCH:${name}`);
    const authority = unwrapOption(metadata.upgradeAuthority);
    if (authority !== pin.upgradeAuthority) throw new Error(`MANIFEST_UPGRADE_AUTHORITY_MISMATCH:${name}`);
    const executable = data.data.subarray(programDataDecoder.fixedSize);
    if (executable.length < pin.buildBytes || executable.subarray(pin.buildBytes).some(x => x !== 0)
      || await sha256(executable.subarray(0, pin.buildBytes)) !== pin.buildSha256) {
      throw new Error(`MANIFEST_PROGRAM_HASH_MISMATCH:${name}`);
    }
    result[name] = { address: pin.address, programData: expectedData, buildSha256: pin.buildSha256,
      buildBytes: pin.buildBytes, upgradeAuthority: authority, deploySlot: metadata.slot.toString() };
  }
  return result;
}

/** Discover identities from finalized chain state and verify them against independent build pins. */
export async function generateSolanaManifest(input: GenerateManifestInput): Promise<SolanaManifest> {
  const { rpc, trusted } = input;
  if (input.cluster !== trusted.cluster) throw new Error('MANIFEST_CLUSTER_MISMATCH');
  requireEqual(input.altAddresses, trusted.altAddresses, 'MANIFEST_ALT_IDENTITY_MISMATCH');
  const genesisHash = await rpc.getGenesisHash().send();
  if (genesisHash !== trusted.genesisHash) throw new Error('MANIFEST_GENESIS_MISMATCH');
  const slot = await rpc.getSlot({ commitment: 'finalized' }).send();
  const block = await rpc.getBlock(slot, { commitment: 'finalized', transactionDetails: 'none', rewards: false }).send();
  if (!block) throw new Error('MANIFEST_VERIFICATION_BLOCK_MISSING');
  const read = reader(rpc, slot);
  const programs = await readPrograms(read, trusted);
  const e = PROGRAMS.engine, o = PROGRAMS.oracle, v = PROGRAMS.venue, n = PROGRAMS.native;
  const pdas: SolanaManifest['pdas'] = {
    global: await pda(e, 'global'), registry: await pda(o, 'oracle'),
    registrySigner: await pda(o, 'registry_signer'), resolutionSigner: await pda(o, 'resolution_signer'),
    collateralVault: await pda(e, 'collateral_vault'), collateralVaultToken: await pda(e, 'collateral_vault', 'token'),
    treasury: await pda(o, 'treasury'), treasuryToken: await pda(o, 'treasury', 'token'),
    venue: await pda(v, 'venue'), venueEscrow: await pda(v, 'escrow'), nativeConfig: null,
  };
  const global = await read.anchor(address(pdas.global), e, 'global', engine.getGlobalDecoder(), engine.GLOBAL_DISCRIMINATOR);
  const config = await read.anchor(address(pdas.registry), o, 'registry', oracle.getOracleConfigDecoder(), oracle.ORACLE_CONFIG_DISCRIMINATOR);
  const venueConfig = await read.anchor(address(pdas.venue), v, 'venue', venue.getVenueConfigDecoder(), venue.VENUE_CONFIG_DISCRIMINATOR);
  requireEqual(global.registry, pdas.registrySigner, 'MANIFEST_CONFIGURATION_MISMATCH:registrySigner');
  requireEqual(global.resolutionAuthority, pdas.resolutionSigner, 'MANIFEST_CONFIGURATION_MISMATCH:resolutionSigner');
  requireEqual(config.usdc, global.mint, 'MANIFEST_CONFIGURATION_MISMATCH:collateral');
  requireEqual(venueConfig.bondMint, global.mint, 'MANIFEST_CONFIGURATION_MISMATCH:bondMint');
  requireEqual(hex(global.clusterTag), hex(config.clusterTag), 'MANIFEST_CONFIGURATION_MISMATCH:clusterTag');
  if (config.factory !== e && config.factory !== n) throw new Error('MANIFEST_CONFIGURATION_MISMATCH:factory');
  const globalsAddress = await pda(o, 'globals', getU32Encoder().encode(config.globalsVersion));
  const globals = await read.anchor(globalsAddress, o, 'globals', oracle.getGlobalsAccountDecoder(), oracle.GLOBALS_ACCOUNT_DISCRIMINATOR);
  requireEqual(globals.version, config.globalsVersion, 'MANIFEST_CONFIGURATION_MISMATCH:globalsVersion');
  await read.anchor(address(pdas.collateralVault), e, 'collateralVault', engine.getCollateralVaultDecoder(), engine.COLLATERAL_VAULT_DISCRIMINATOR);
  await read.anchor(address(pdas.treasury), o, 'treasury', oracle.getTreasuryDecoder(), oracle.TREASURY_DISCRIMINATOR);
  const collateral = await read.mint(global.mint, 'collateral');
  const mintIdentities = [{ label: 'collateral', value: collateral }];
  if (collateral.decimals !== global.decimals || collateral.decimals !== 6) throw new Error('MANIFEST_MINT_DECIMALS_MISMATCH:collateral');
  await read.token(address(pdas.collateralVaultToken), global.mint, address(pdas.collateralVault), 'collateralVaultToken');
  await read.token(address(pdas.treasuryToken), global.mint, address(pdas.treasury), 'treasuryToken');
  await read.token(address(pdas.venueEscrow), global.mint, address(pdas.venue), 'venueEscrow');
  const nativeAddress = await pda(n, 'native_config');
  let nativeConfiguration: SolanaManifest['configuration']['native'] = null;
  let nativeConfig: native.NativeConfig | null = null;
  if (await read.read(nativeAddress, 'nativeConfig', true)) {
    const cfg = await read.anchor(nativeAddress, n, 'nativeConfig', native.getNativeConfigDecoder(), native.NATIVE_CONFIG_DISCRIMINATOR);
    nativeConfig = cfg;
    requireEqual(cfg.oracleProgram, o, 'MANIFEST_CONFIGURATION_MISMATCH:nativeOracle');
    requireEqual(cfg.collateral, global.mint, 'MANIFEST_CONFIGURATION_MISMATCH:nativeCollateral');
    pdas.nativeConfig = nativeAddress;
    nativeConfiguration = { governance: cfg.governance };
  }
  const configuration: SolanaManifest['configuration'] = {
    governance: global.governance, oracleGovernance: config.governance, guardian: config.guardian, lister: config.lister,
    factory: config.factory, treasury: global.treasury, backstopAllocator: global.backstopAllocator,
    clusterTag: hex(global.clusterTag), creChainSelector: config.creChainSelector.toString(), pricingProfile: global.pricingProfile,
    globalsVersion: config.globalsVersion, activeTrustSetId: config.activeTrustSetId, simMode: config.simMode,
    venue: { arbiter: venueConfig.arbiter, minimumBond: venueConfig.minimumBond.toString(), burnedBondBps: venueConfig.burnedBondBps },
    native: nativeConfiguration,
  };
  const markets: SolanaManifest['markets'] = [];
  for (const id of input.marketIds) {
    if (id.length !== 32) throw new Error('MANIFEST_MARKET_ID_INVALID');
    const marketId = hex(id), coreAddress = await pda(o, 'market_core', id), resolutionAddress = await pda(o, 'resolution', id);
    const core = await read.anchor(coreAddress, o, 'marketCore', oracle.getMarketCoreDecoder(), oracle.MARKET_CORE_DISCRIMINATOR);
    const resolution = await read.anchor(resolutionAddress, o, 'resolution', oracle.getResolutionDecoder(), oracle.RESOLUTION_DISCRIMINATOR);
    requireEqual(hex(core.marketId), marketId, 'MANIFEST_MARKET_IDENTITY_MISMATCH:marketId');
    requireEqual(hex(resolution.marketId), marketId, 'MANIFEST_MARKET_IDENTITY_MISMATCH:resolution');
    if (core.engineProgram !== e) throw new Error('MANIFEST_UNSUPPORTED_MARKET_KIND');
    const marketAddress = await pda(e, 'market', id);
    requireEqual(core.engine, marketAddress, 'MANIFEST_MARKET_IDENTITY_MISMATCH:engine');
    const market = await read.anchor(marketAddress, e, 'market', engine.getMarketAccountDecoder(), engine.MARKET_ACCOUNT_DISCRIMINATOR);
    requireEqual(hex(market.marketId), marketId, 'MANIFEST_MARKET_IDENTITY_MISMATCH:engineMarketId');
    if (market.status !== 1) throw new Error('MANIFEST_MARKET_NOT_INITIALIZED');
    const listing = decodeEngineListing(new Uint8Array(market.engine));
    requireEqual(hex(listing.marketId), marketId, 'MANIFEST_MARKET_IDENTITY_MISMATCH:listingMarketId');
    requireEqual(listing.token, global.mint, 'MANIFEST_MARKET_IDENTITY_MISMATCH:collateral');
    requireEqual(listing.registry, pdas.registrySigner, 'MANIFEST_MARKET_IDENTITY_MISMATCH:registry');
    requireEqual(listing.resolutionAuthority, pdas.resolutionSigner, 'MANIFEST_MARKET_IDENTITY_MISMATCH:resolutionAuthority');
    requireEqual(listing.scheduledT.toString(), core.tau.toString(), 'MANIFEST_MARKET_IDENTITY_MISMATCH:scheduledT');
    requireEqual(hex(listing.rulesHash), hex(core.rulesHash), 'MANIFEST_MARKET_IDENTITY_MISMATCH:rulesHash');
    const listingHash = hex(market.listingHash), sourceId = hex(listing.indexSourceId);
    const { book, traders, observations, reserve } = market;
    const childBook = await read.anchor(book, e, 'book', engine.getBookAccountDecoder(), engine.BOOK_ACCOUNT_DISCRIMINATOR);
    const childTraders = await read.anchor(traders, e, 'traders', engine.getTraderTableDecoder(), engine.TRADER_TABLE_DISCRIMINATOR);
    const childObservations = await read.anchor(observations, e, 'observations', engine.getObservationStoreDecoder(), engine.OBSERVATION_STORE_DISCRIMINATOR);
    const childReserve = await read.anchor(reserve, e, 'reserve', engine.getReserveVaultDecoder(), engine.RESERVE_VAULT_DISCRIMINATOR);
    for (const [label, child] of [['book', childBook], ['traders', childTraders], ['observations', childObservations], ['reserve', childReserve]] as const) {
      requireEqual(child.market, marketAddress, `MANIFEST_MARKET_IDENTITY_MISMATCH:${label}`);
    }
    requireEqual(childBook.capacity, market.bookCapacity, 'MANIFEST_MARKET_IDENTITY_MISMATCH:bookCapacity');
    for (const [label, key, size] of [
      ['book', book, ENGINE_ACCOUNT_LAYOUT.bookFixedBytes + childBook.capacity * ENGINE_ACCOUNT_LAYOUT.orderBytes],
      ['traders', traders, ENGINE_ACCOUNT_LAYOUT.headerBytes + childTraders.rows * ENGINE_ACCOUNT_LAYOUT.rowBytes],
      ['observations', observations, ENGINE_ACCOUNT_LAYOUT.observationBytes],
      ['reserve', reserve, ENGINE_ACCOUNT_LAYOUT.reserveBytes],
    ] as const) {
      requireEqual((await read.read(key, label))!.data.length, size, `MANIFEST_ACCOUNT_LAYOUT_MISMATCH:${label}`);
    }
    const vaultAddress = await pda(n, 'outcome_vault', id);
    let outcomes: SolanaManifest['markets'][number]['outcomes'] = null;
    if (await read.read(vaultAddress, 'outcomeVault', true)) {
      const vault = await read.anchor(vaultAddress, n, 'outcomeVault', native.getOutcomeVaultDecoder(), native.OUTCOME_VAULT_DISCRIMINATOR);
      requireEqual(hex(vault.marketId), marketId, 'MANIFEST_MARKET_IDENTITY_MISMATCH:outcomeMarketId');
      requireEqual(vault.registry, pdas.registrySigner, 'MANIFEST_MARKET_IDENTITY_MISMATCH:outcomeRegistry');
      requireEqual(vault.collateral, global.mint, 'MANIFEST_MARKET_IDENTITY_MISMATCH:outcomeCollateral');
      requireEqual(vault.engine, marketAddress, 'MANIFEST_MARKET_IDENTITY_MISMATCH:outcomeEngine');
      requireEqual(vault.engineProgram, core.engineProgram, 'MANIFEST_MARKET_IDENTITY_MISMATCH:outcomeProgram');
      requireEqual(hex(vault.rulesHash), hex(core.rulesHash), 'MANIFEST_MARKET_IDENTITY_MISMATCH:outcomeRules');
      requireEqual(vault.scheduledT.toString(), core.tau.toString(), 'MANIFEST_MARKET_IDENTITY_MISMATCH:outcomeTime');
      const yesAddress = await pda(n, 'yes', id), noAddress = await pda(n, 'no', id), escrow = await pda(n, 'outcome_escrow', id);
      requireEqual(vault.yes, yesAddress, 'MANIFEST_PDA_MISMATCH:yesMint');
      requireEqual(vault.no, noAddress, 'MANIFEST_PDA_MISMATCH:noMint');
      const yes = await read.mint(yesAddress, 'yes'), no = await read.mint(noAddress, 'no');
      mintIdentities.push({ label: 'yes', value: yes }, { label: 'no', value: no });
      for (const [label, mint] of [['yes', yes], ['no', no]] as const) {
        if (mint.decimals !== 6) throw new Error(`MANIFEST_MINT_DECIMALS_MISMATCH:${label}`);
        if (mint.mintAuthority !== vaultAddress || mint.freezeAuthority !== null) throw new Error(`MANIFEST_MINT_AUTHORITY_MISMATCH:${label}`);
      }
      await read.token(escrow, global.mint, vaultAddress, 'outcomeEscrow');
      outcomes = { vault: vaultAddress, escrow, yes, no };
    }
    markets.push({ marketId, marketCore: coreAddress, resolution: resolutionAddress, engine: marketAddress, engineProgram: core.engineProgram,
      kind: 'perpetual', listingHash, sourceId, rulesHash: hex(core.rulesHash), specHash: hex(core.specHash), gateHash: hex(core.gateHash),
      scheduledT: core.tau.toString(), globalsVersion: resolution.globalsVersion, trustSetId: resolution.trustSetId,
      book, traders, observations, reserve, outcomes });
  }
  const addressLookupTables: SolanaManifest['addressLookupTables'] = [];
  for (const key of input.altAddresses) addressLookupTables.push(await read.lookupTable(key));
  // An upgrade/config change during discovery invalidates the result. Account
  // reads are finalized with minContextSlot; Solana RPC offers no historical
  // account snapshot at an arbitrary slot, so do not claim that it does.
  requireEqual(await readPrograms(read, trusted), programs, 'MANIFEST_DEPLOYMENT_CHANGED');
  requireEqual(await read.anchor(address(pdas.global), e, 'global', engine.getGlobalDecoder(), engine.GLOBAL_DISCRIMINATOR), global, 'MANIFEST_DEPLOYMENT_CHANGED');
  requireEqual(await read.anchor(address(pdas.registry), o, 'registry', oracle.getOracleConfigDecoder(), oracle.ORACLE_CONFIG_DISCRIMINATOR), config, 'MANIFEST_DEPLOYMENT_CHANGED');
  requireEqual(await read.anchor(address(pdas.venue), v, 'venue', venue.getVenueConfigDecoder(), venue.VENUE_CONFIG_DISCRIMINATOR), venueConfig, 'MANIFEST_DEPLOYMENT_CHANGED');
  const nativeStillExists = await read.read(nativeAddress, 'nativeConfig', true);
  requireEqual(nativeStillExists ? await read.anchor(nativeAddress, n, 'nativeConfig', native.getNativeConfigDecoder(), native.NATIVE_CONFIG_DISCRIMINATOR) : null,
    nativeConfig, 'MANIFEST_DEPLOYMENT_CHANGED');
  for (const { label, value } of mintIdentities) requireEqual(await read.mint(value.address, label), value, 'MANIFEST_DEPLOYMENT_CHANGED');
  for (const table of addressLookupTables) requireEqual(await read.lookupTable(address(table.address)), table, 'MANIFEST_DEPLOYMENT_CHANGED');
  for (const market of markets) {
    const resolution = await read.anchor(address(market.resolution), o, 'resolution', oracle.getResolutionDecoder(), oracle.RESOLUTION_DISCRIMINATOR);
    requireEqual([resolution.globalsVersion, resolution.trustSetId], [market.globalsVersion, market.trustSetId], 'MANIFEST_DEPLOYMENT_CHANGED');
  }
  requireEqual(await rpc.getGenesisHash().send(), genesisHash, 'MANIFEST_GENESIS_MISMATCH');
  const startBlock = await rpc.getBlock(slot, { commitment: 'finalized', transactionDetails: 'none', rewards: false }).send();
  if (startBlock?.blockhash !== block.blockhash) throw new Error('MANIFEST_VERIFICATION_BLOCK_MISMATCH');
  const finalSlot = await rpc.getSlot({ commitment: 'finalized', minContextSlot: read.contextSlot() }).send();
  const finalBlock = await rpc.getBlock(finalSlot, { commitment: 'finalized', transactionDetails: 'none', rewards: false }).send();
  if (!finalBlock) throw new Error('MANIFEST_VERIFICATION_BLOCK_MISSING');
  const deploySlot = names.reduce((max, name) => BigInt(programs[name].deploySlot) > max ? BigInt(programs[name].deploySlot) : max, 0n).toString();
  if (BigInt(deploySlot) > finalSlot) throw new Error('MANIFEST_VERIFICATION_SLOT_PRECEDES_DEPLOYMENT');
  return parseSolanaManifest({ manifestVersion: 2, chain: 'solana', cluster: input.cluster, genesisHash, programs, pdas, configuration,
    mints: { collateral }, markets, addressLookupTables, deploySlot, verifiedAt: { slot: finalSlot.toString(), blockhash: finalBlock.blockhash } });
}

// SD-42: operational state routine governance changes is an informational
// snapshot, never compared: trust-set/globals versions (config and market
// resolution), the lister, and collateral mint authorities (external USDC). ALT
// contents/authority/slots are not compared either: only each pinned ALT address,
// which generation re-reads as an active lookup table.
const SNAPSHOT = new Set(['activeTrustSetId', 'globalsVersion', 'trustSetId', 'lister', 'mintAuthority', 'freezeAuthority']);
const PRUNED = [SOLANA_ERROR__JSON_RPC__SERVER_ERROR_BLOCK_CLEANED_UP, SOLANA_ERROR__JSON_RPC__SERVER_ERROR_BLOCK_NOT_AVAILABLE,
  SOLANA_ERROR__JSON_RPC__SERVER_ERROR_LONG_TERM_STORAGE_SLOT_SKIPPED, SOLANA_ERROR__JSON_RPC__SERVER_ERROR_SLOT_SKIPPED] as const;

/** Verify a candidate against independent pins and the actual finalized deployment. */
export async function verifySolanaManifest(value: unknown, input: { rpc: ManifestRpc; trusted: ManifestTrust }): Promise<void> {
  const manifest = parseSolanaManifest(value);
  if (manifest.cluster !== input.trusted.cluster) throw new Error('MANIFEST_CLUSTER_MISMATCH');
  if (manifest.genesisHash !== input.trusted.genesisHash) throw new Error('MANIFEST_GENESIS_MISMATCH');
  requireEqual(manifest.addressLookupTables.map(table => table.address), input.trusted.altAddresses, 'MANIFEST_ALT_IDENTITY_MISMATCH');
  if (BigInt(manifest.deploySlot) > BigInt(manifest.verifiedAt.slot)) throw new Error('MANIFEST_VERIFICATION_SLOT_PRECEDES_DEPLOYMENT');
  const current = await generateSolanaManifest({ ...input, cluster: manifest.cluster,
    marketIds: manifest.markets.map(m => Uint8Array.from(m.marketId.match(/../g)!, byte => Number.parseInt(byte, 16))),
    altAddresses: manifest.addressLookupTables.map(a => address(a.address)) });
  // SD-42: the verification block is evidence only. A pruned or skipped slot is
  // tolerated; a present block with another hash, or a slot not yet finalized, is not.
  if (BigInt(manifest.verifiedAt.slot) > BigInt(current.verifiedAt.slot)) throw new Error('MANIFEST_VERIFICATION_BLOCK_MISMATCH');
  const evidence = await input.rpc.getBlock(BigInt(manifest.verifiedAt.slot), { commitment: 'finalized', transactionDetails: 'none', rewards: false }).send()
    .catch((error: unknown) => { if (PRUNED.some(code => isSolanaError(error, code))) return null; throw error; });
  if (evidence && evidence.blockhash !== manifest.verifiedAt.blockhash) throw new Error('MANIFEST_VERIFICATION_BLOCK_MISMATCH');
  // `current` carries the trusted pins (the deployed bytes and authority must
  // equal them), so one field-by-field comparison also checks candidate vs pins.
  const fields = <T extends object>(candidate: T, actual: T, message: (field: string) => string) => {
    for (const field of Object.keys(actual) as (keyof T & string)[]) if (!SNAPSHOT.has(field)) requireEqual(candidate[field], actual[field], message(field));
  };
  const programErrors: Record<string, string> = { address: 'MANIFEST_PROGRAM_ID_MISMATCH', buildSha256: 'MANIFEST_PROGRAM_HASH_MISMATCH',
    buildBytes: 'MANIFEST_PROGRAM_HASH_MISMATCH', upgradeAuthority: 'MANIFEST_UPGRADE_AUTHORITY_MISMATCH' };
  for (const name of names) fields(manifest.programs[name], current.programs[name], f => `${programErrors[f] ?? 'MANIFEST_PROGRAM_METADATA_MISMATCH'}:${name}`);
  fields(manifest.pdas, current.pdas, f => `MANIFEST_PDA_MISMATCH:${f}`);
  fields(manifest.mints.collateral, current.mints.collateral, f => `MANIFEST_MINT_${f === 'decimals' ? 'DECIMALS' : 'IDENTITY'}_MISMATCH:collateral`);
  requireEqual(manifest.deploySlot, current.deploySlot, 'MANIFEST_DEPLOY_SLOT_MISMATCH');
  fields(manifest.configuration, current.configuration, f => `MANIFEST_CONFIGURATION_MISMATCH:${f}`);
  for (const [i, market] of current.markets.entries()) {
    fields(manifest.markets[i]!, market, f => f === 'marketCore' || f === 'resolution' ? `MANIFEST_PDA_MISMATCH:${f}` : `MANIFEST_MARKET_IDENTITY_MISMATCH:${f}`);
  }
}
