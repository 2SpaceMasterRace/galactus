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

/** galactus serve answered 404: the thing asked for does not exist. */
export class NotFound extends Data.TaggedError("NotFound")<{
  readonly url: string;
}> {
  override get message() {
    return `galactus serve has nothing at ${this.url}.`;
  }
}

/** A saved view file could not be read as a view. */
export class ViewInvalid extends Data.TaggedError("ViewInvalid")<{
  readonly detail: string;
}> {
  override get message() {
    return `That file is not a saved Galactus view: ${this.detail}. Export a view from this page to see the expected format.`;
  }
}

/** The browser refused to store the view (private mode or storage full). */
export class StorageUnavailable extends Data.TaggedError("StorageUnavailable")<{
  readonly detail: string;
}> {
  override get message() {
    return `The browser would not save the view: ${this.detail}. Export it as a file instead.`;
  }
}
