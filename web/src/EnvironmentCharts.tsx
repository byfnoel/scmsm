import {
  Area,
  AreaChart,
  CartesianGrid,
  ResponsiveContainer,
  Tooltip,
  XAxis,
  YAxis,
} from 'recharts'

type ChartPoint = {
  temperature_c: number
  humidity_percent: number
  time: string
}

type Props = {
  data: ChartPoint[]
  loading: boolean
}

function EnvironmentCharts({ data, loading }: Props) {
  if (!data.length) {
    return <div className="chart-empty">{loading ? 'Loading readings…' : 'Waiting for DHT11 readings'}</div>
  }

  return (
    <div className="environment-charts">
      <div>
        <h3>Temperature °C</h3>
        <ResponsiveContainer width="100%" height={150}>
          <AreaChart data={data}>
            <defs>
              <linearGradient id="temperatureFill" x1="0" y1="0" x2="0" y2="1">
                <stop offset="5%" stopColor="#167f70" stopOpacity={0.24} />
                <stop offset="95%" stopColor="#167f70" stopOpacity={0} />
              </linearGradient>
            </defs>
            <CartesianGrid strokeDasharray="3 3" vertical={false} />
            <XAxis dataKey="time" tick={{ fontSize: 10 }} minTickGap={24} />
            <YAxis width={35} tick={{ fontSize: 10 }} />
            <Tooltip />
            <Area
              type="monotone"
              dataKey="temperature_c"
              name="Temperature (°C)"
              stroke="#167f70"
              fill="url(#temperatureFill)"
            />
          </AreaChart>
        </ResponsiveContainer>
      </div>
      <div>
        <h3>Humidity % RH</h3>
        <ResponsiveContainer width="100%" height={150}>
          <AreaChart data={data}>
            <defs>
              <linearGradient id="humidityFill" x1="0" y1="0" x2="0" y2="1">
                <stop offset="5%" stopColor="#e2762f" stopOpacity={0.24} />
                <stop offset="95%" stopColor="#e2762f" stopOpacity={0} />
              </linearGradient>
            </defs>
            <CartesianGrid strokeDasharray="3 3" vertical={false} />
            <XAxis dataKey="time" tick={{ fontSize: 10 }} minTickGap={24} />
            <YAxis width={35} tick={{ fontSize: 10 }} />
            <Tooltip />
            <Area
              type="monotone"
              dataKey="humidity_percent"
              name="Humidity (% RH)"
              stroke="#e2762f"
              fill="url(#humidityFill)"
            />
          </AreaChart>
        </ResponsiveContainer>
      </div>
    </div>
  )
}

export default EnvironmentCharts
