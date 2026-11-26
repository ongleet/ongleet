export type Review = {
  id: string;
  author: { login: string } | null;
  state: string;
  submittedAt: string | null;
  body?: string;
  comments?: { totalCount: number };
  url?: string;
};
export type ReviewCursor = { through: string; ids: string[] };

export function otherReviews(reviews: Review[], viewer: string): Review[] {
  return reviews.filter(
    (review) =>
      review.author?.login &&
      review.author.login.toLowerCase() !== viewer.toLowerCase() &&
      review.state !== 'PENDING' &&
      review.submittedAt &&
      Number.isFinite(Date.parse(review.submittedAt)),
  );
}
export function unreadReviews(reviews: Review[], cursor: ReviewCursor): Review[] {
  return reviews.filter(
    (review) =>
      review.submittedAt! > cursor.through ||
      (review.submittedAt === cursor.through && !cursor.ids.includes(review.id)),
  );
}
export function acknowledgeReviews(
  reviews: Review[],
  previous: ReviewCursor = { through: '', ids: [] },
): ReviewCursor {
  const through = reviews.reduce(
    (latest, review) => (review.submittedAt! > latest ? review.submittedAt! : latest),
    previous.through,
  );
  return {
    through,
    ids: [
      ...new Set([
        ...(through === previous.through ? previous.ids : []),
        ...reviews.filter((review) => review.submittedAt === through).map((review) => review.id),
      ]),
    ],
  };
}

/** Reviews with inline comments or a nonempty summary can request follow-up work. */
export function reviewsWithComments(reviews: Review[]): Review[] {
  return reviews.filter(
    (review) => !!review.body?.trim() || (review.comments?.totalCount ?? 0) > 0,
  );
}

export const DEFAULT_REVIEW_PROMPT =
  'Read the new pull request review comments below, check them against the code, and start fixing the relevant issues. Run appropriate checks and explain any feedback you do not apply.';

export function reviewPrompt(prompt: string, url: string, reviews: Review[]): string {
  const text = `${prompt.trim()}\n\nPull request: ${url}\nNew reviews:\n${reviews
    .map((review) => `${review.author?.login ?? 'Deleted user'}: ${review.url ?? review.id}`)
    .join('\n')}`;
  if (!prompt.trim() || new TextEncoder().encode(text).length > 8191)
    throw new Error('Review prompt must be nonempty and fit within 8 KiB including review links.');
  return text;
}
