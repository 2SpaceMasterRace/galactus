import { Context, Duration, Effect, Layer, Predicate, Schedule, Schema } from "effect";
import { FetchHttpClient, HttpClient, HttpClientRequest } from "effect/http";
import { ApiUnavailable, NotFound, SchemaMismatch } from "./errors.ts";

/**
 * Reads give up after 5 s: galactus serve runs on this machine, so a slower
 * answer means it is stuck, and the caller shows the last state instead.
 */
const requestTimeout = Duration.seconds(5);

/**
 * Three retries at 200, 400 and 800 ms ride out a server restart (about a
 * second) without making the user wait more than ~1.5 s on a real outage.
 */
const readRetry = { schedule: Schedule.exponential(Duration.millis(200)), times: 3 } as const;

/** JSON over HTTP to galactus serve, decoded once here at the boundary. */
export class ApiClient extends Context.Service<
  ApiClient,
  {
    /** GET and decode. Retried with backoff while the server is unreachable. */
    readonly getJson: <A, I>(
      path: string,
      schema: Schema.Codec<A, I>,
    ) => Effect.Effect<A, ApiUnavailable | NotFound | SchemaMismatch>;
    /** PUT a JSON body. Not retried: the caller decides whether to try again. */
    readonly putJson: <A, I>(
      path: string,
      schema: Schema.Codec<A, I>,
      value: A,
    ) => Effect.Effect<void, ApiUnavailable | SchemaMismatch>;
  }
>()("galactus/ApiClient") {}

/** ApiClient on top of any HttpClient; tests provide a fake one. */
export const makeApiClient = (baseUrl: string) =>
  Effect.gen(function* () {
    const http = yield* HttpClient.HttpClient;
    const urlOf = (path: string) => new URL(path, baseUrl).href;

    const getJson = <A, I>(path: string, schema: Schema.Codec<A, I>) => {
      const url = urlOf(path);
      const unavailable = () => new ApiUnavailable({ url });
      const attempt: Effect.Effect<unknown, ApiUnavailable | NotFound> = http.get(url).pipe(
        Effect.timeout(requestTimeout),
        Effect.mapError(unavailable),
        Effect.flatMap((response): Effect.Effect<unknown, ApiUnavailable | NotFound> =>
          response.status === 404
            ? Effect.fail(new NotFound({ url }))
            : response.status >= 200 && response.status < 300
              ? response.json.pipe(Effect.mapError(unavailable))
              : Effect.fail(unavailable()),
        ),
      );
      return attempt.pipe(
        // Only an unreachable server is worth asking again; a 404 or bad data will not change.
        Effect.retry({
          ...readRetry,
          while: (error) => Predicate.isTagged(error, "ApiUnavailable"),
        }),
        Effect.flatMap((json) =>
          Schema.decodeUnknownEffect(schema)(json).pipe(
            Effect.mapError((error) => new SchemaMismatch({ detail: error.message })),
          ),
        ),
      );
    };

    const putJson = <A, I>(path: string, schema: Schema.Codec<A, I>, value: A) => {
      const url = urlOf(path);
      return Schema.encodeEffect(schema)(value).pipe(
        Effect.mapError((error) => new SchemaMismatch({ detail: error.message })),
        Effect.flatMap((body) =>
          HttpClientRequest.put(url).pipe(
            HttpClientRequest.bodyJson(body),
            Effect.mapError(() => new ApiUnavailable({ url })),
          ),
        ),
        Effect.flatMap((request) =>
          http.execute(request).pipe(
            Effect.timeout(requestTimeout),
            Effect.mapError(() => new ApiUnavailable({ url })),
          ),
        ),
        Effect.flatMap((response) =>
          response.status >= 200 && response.status < 300
            ? Effect.void
            : Effect.fail(new ApiUnavailable({ url })),
        ),
      );
    };

    return ApiClient.of({ getJson, putJson });
  });

/** Live layer: the browser's fetch, against galactus serve on the page's own origin. */
export const liveApiClient = (baseUrl: string): Layer.Layer<ApiClient> =>
  Layer.effect(ApiClient, makeApiClient(baseUrl)).pipe(Layer.provide(FetchHttpClient.layer));
