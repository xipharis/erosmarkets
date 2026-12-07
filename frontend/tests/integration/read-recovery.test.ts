import assert from "node:assert/strict";
import { test } from "node:test";
import { BaseError, ContractFunctionRevertedError, ContractFunctionZeroDataError } from "viem";
import { QueryClient, QueryObserver } from "@tanstack/react-query";
import { client, ladderOptions } from "../../src/lib/reads";
import { markets } from "../../src/config/deployment";
import { resolveMarket } from "../../src/lib/market-discovery";
import { isContractRevert, isMissingContract } from "../../src/lib/read-errors";

const engine = "0x1111111111111111111111111111111111111111";

test("contract rejection and missing code remain distinct from transport failures", () => {
  const revert = new ContractFunctionRevertedError({ abi: [], functionName: "rollPage" });
  assert.equal(isContractRevert(new BaseError("wrapped", { cause: revert })), true);
  assert.equal(isMissingContract(new ContractFunctionZeroDataError({ functionName: "listing" })), true);
  assert.equal(isContractRevert(new BaseError("HTTP 429")), false);
  assert.equal(isMissingContract(new Error("Network offline")), false);
});

test("only manifest-backed terminals are exposed; unknown addresses never become unusable trading pages", async (t) => {
  const read = t.mock.method(client, "readContract", async () => { throw new Error("RPC unavailable"); });
  assert.equal(await resolveMarket(engine), undefined);
  assert.equal(await resolveMarket("not-an-address"), undefined);
  assert.equal(await resolveMarket(markets[0].engine), markets[0]);
  assert.equal(read.mock.callCount(), 0);
});

