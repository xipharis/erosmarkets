import { fixtureService, type Fixture } from './fixture.js';

let input = '';
for await (const chunk of process.stdin) input += chunk.toString();
const { fixture, path, rpcUrl }: { fixture: Fixture; path: string; rpcUrl: string } = JSON.parse(input);
const { service, deposit, journal } = await fixtureService(fixture, path, rpcUrl);
try { await service.submit({ id: 'accepted-before-crash', instructions: [deposit] }); }
finally { journal.close(); }
