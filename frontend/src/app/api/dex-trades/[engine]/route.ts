import { dexTrades, dexTradeResponse } from '@/server/dex-trades';

export const runtime = 'nodejs';
export const dynamic = 'force-dynamic';

export async function GET(_request: Request, { params }: { params: Promise<{ engine: string }> }) {
  return dexTradeResponse((await params).engine, dexTrades);
}
