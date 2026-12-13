import { ipc } from "../../lib/ipc";
import type { RelayReadMap, RelayRequest } from "../../lib/ipc/relay";
import { ApiResponseError, unwrapResult } from "../../lib/ipc/result";

export async function readDesktop<R extends RelayRequest>(
  request: R,
  signal?: AbortSignal,
): Promise<RelayReadMap[R["kind"]]> {
  signal?.throwIfAborted();
  const response = await ipc.relay.read(request);
  signal?.throwIfAborted();
  const value = unwrapResult(response);
  if (value.kind !== request.kind)
    throw new ApiResponseError({
      code: "MALFORMED_OUTPUT",
      message: "Unexpected desktop readout.",
      retryable: false,
    });
  return value.data as RelayReadMap[R["kind"]];
}
