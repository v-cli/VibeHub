import contract from "../../src-tauri/tests/fixtures/protocol/contract-v1.json";
import { ERROR_CODES, TASK_EVENT_TYPES } from "../../src/types/contracts";

describe("Protocol v1 frozen contract", () => {
  it("keeps TypeScript error codes aligned with the shared fixture", () => {
    expect(ERROR_CODES).toEqual(contract.errorCodes);
  });

  it("keeps task event names aligned with the shared fixture", () => {
    expect(TASK_EVENT_TYPES).toEqual(contract.taskEventTypes);
  });
});
