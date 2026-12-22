import { Link } from '../../components/Link';

export default function ErrorPage() {
  return (
    <div className="mx-auto max-w-6xl px-5 py-24 sm:px-8">
      <h1 className="t-title mb-3">There is no page here</h1>
      <p className="t-lede mb-7 max-w-[52ch]">
        It may have moved when the guides were split. The docs index lists every page.
      </p>
      <Link href="/docs" className="btn btn-primary">
        Open the docs
      </Link>
    </div>
  );
}
