export interface AuthorValues {
  name: string;
  email: string;
}
export interface PairAuthor {
  repositoryLocal: { name: string | null; email: string | null };
  bound: AuthorValues | null;
}
export type AuthorChange =
  ({ kind: "bind" } & AuthorValues) | { kind: "unbind" };
type Scope = { projectId: string; pairId: string };
export type AuthorRequest =
  | ({ kind: "inspect" } & Scope)
  | ({ kind: "prepare"; change: AuthorChange } & Scope)
  | ({ kind: "confirm"; confirmationId: string } & Scope)
  | { kind: "discard"; confirmationId: string };
export interface AuthorReview {
  before: PairAuthor;
  after: AuthorValues | null;
  confirmationId: string | null;
}
export type AuthorReadout =
  | { kind: "state"; data: PairAuthor }
  | { kind: "applied"; data: PairAuthor }
  | { kind: "prepared"; data: AuthorReview }
  | { kind: "rejected"; data: string }
  | { kind: "discarded"; data: boolean }
  | { kind: "unknown" };
