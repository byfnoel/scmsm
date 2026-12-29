import { useEffect, useState } from 'react'
import Dashboard from './Dashboard'
import { api, type User } from './api'
import './App.css'

type Page = 'home' | 'login'

function App() {
  const [page, setPage] = useState<Page>('home')
  const [authenticated, setAuthenticated] = useState(false)
  const [email, setEmail] = useState('')
  const [authError, setAuthError] = useState('')

  useEffect(() => {
    api<User>('/api/auth/me')
      .then((user) => {
        setEmail(user.email)
        setAuthenticated(true)
      })
      .catch(() => {
        setAuthenticated(false)
      })
  }, [])

  const navigate = (nextPage: Page) => {
    setPage(nextPage)
  }

  const handleLogin = (event: React.SubmitEvent<HTMLFormElement>) => {
    event.preventDefault()
    setAuthError('')
    const form = new FormData(event.currentTarget)
    void api<User>('/api/auth/login', {
      method: 'POST',
      body: JSON.stringify({
        email: form.get('email'),
        password: form.get('password'),
      }),
    })
      .then((user) => {
        setEmail(user.email)
        setAuthenticated(true)
        setPage('home')
      })
      .catch((error: Error) => {
        setAuthError(error.message === 'Unauthorized' ? 'Email or password is incorrect.' : error.message)
      })
  }

  const handleLogout = () => {
    void api<void>('/api/auth/logout', { method: 'POST' }).catch(() => {
      setAuthError('The server had an error while processing your requests. Please try again.')
    })
    setAuthenticated(false)
    setEmail('')
    setPage('home')
  }

  if (authenticated) {
    return (
      <Dashboard
        email={email}
        onLogout={handleLogout}
      />
    )
  }

  return (
    <main className="app">
      <header className="navbar">
        <button className="brand" onClick={() => navigate('home')}>
          <span className="brand-icon">S</span>
          SCMSM
        </button>

        <span className="navbar-title">SUPPLY CHAIN MONITORING</span>

        <nav className="navigation">
          <a
            href="https://github.com/byfnoel/scmsm"
            target="_blank"
            rel="noreferrer"
          >
            Documentation
          </a>

          <button
            className="login-button"
            onClick={() => navigate('login')}
          >
            Sign in
          </button>

          <button
            className="primary-button nav-cta"
            onClick={() => navigate('login')}
          >
            Get started
          </button>
        </nav>
      </header>

      {page === 'home' && (
        <section className="hero">
          <div className="hero-content">

            <h1>
              Know where your products are.
              <span> Know they're safe.</span>
            </h1>

            <p>
              Real-time visibility into environmental conditions
              and the integrity of sensitive goods.
            </p>

          </div>

          <div className="hero-image">
            <div className="image-overlay">
              VISIBILITY. INTEGRITY. ACCOUNTABILITY.
            </div>
          </div>
        </section>
      )}

      {page === 'login' && (
        <section className="auth-container">
          <div className="auth-card">
            <button
              className="back-button"
              onClick={() => navigate('home')}
            >
              ← Back to home
            </button>

            <div className="auth-heading">
              <span className="eyebrow">
                SCMSM ADMINISTRATION
              </span>

              <h2>Welcome back.</h2>
              <p>Sign in to access your monitoring platform.</p>
            </div>

            <form onSubmit={handleLogin}>
              <label htmlFor="email">Email address</label>

              <input
                id="email"
                type="email"
                name="email"
                placeholder="admin@scmsm"
                autoComplete="username"
                value={email}
                onChange={(event) => setEmail(event.target.value)}
                required
              />

              <label htmlFor="password">Password</label>

              <input
                id="password"
                type="password"
                name="password"
                placeholder="Enter your password"
                autoComplete="current-password"
                required
              />

              <button
                className="primary-button submit-button"
                type="submit"
              >
                Sign in <span>→</span>
              </button>
              {authError && <p className="form-error" role="alert">{authError}</p>}
            </form>
          </div>
        </section>
      )}

      <footer>
        <span>© {new Date().getFullYear()} SCMSM</span>
        <span>Visibility. Integrity. Accountability.</span>
      </footer>
    </main>
  )
}

export default App
