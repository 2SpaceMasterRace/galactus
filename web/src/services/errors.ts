import { Data } from "effect";

/** `galactus serve` could not be reached or closed the connection. */
export class ApiUnavailable extends Data.TaggedError("ApiUnavailable")<{
  readonly url: string;
}> {
  override get message() {
    return `Lost connection to galactus serve at ${this.url}.`;
  }
}

/** The server sent data that does not match the contract in schemas/. */
export class SchemaMismatch extends Data.TaggedError("SchemaMismatch")<{
  readonly detail: string;
}> {
  override get message() {
    return `The server sent an event this UI does not understand: ${this.detail}. Update galactus or the UI so both use the same version.`;
  }
}

/** Events between the last one applied and the next one received are missing. */
export class SequenceGap extends Data.TaggedError("SequenceGap")<{
  readonly missing: number;
}> {}
